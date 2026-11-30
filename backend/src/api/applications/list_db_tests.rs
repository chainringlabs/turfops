//! `GET /api/v1/applications` against PostgreSQL: order, paging and the type filter.

use super::db_support::{entry, lawn, reply, request, state, store};
use super::{create_application, list_applications, ListApplicationsQuery};
use crate::models::{Application, ApplicationType};
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use sqlx::PgPool;

fn query(kind: Option<&str>, limit: Option<i64>, offset: Option<i64>) -> ListApplicationsQuery {
    ListApplicationsQuery {
        app_type: kind.map(String::from),
        limit,
        offset,
        scope: None,
    }
}

async fn list(state: &AppState, q: ListApplicationsQuery) -> Vec<Application> {
    list_applications(State(state.clone()), Query(q))
        .await
        .unwrap()
        .0
}

/// `n` mowing entries on distinct dates, oldest first, after the given ones.
async fn mowings(pool: &PgPool, lawn_id: i64, n: u32) {
    let start = chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    for i in 0..n {
        let date = (start + chrono::Duration::days(i.into())).to_string();
        store(pool, &entry(lawn_id, ApplicationType::Mowing, &date, "")).await;
    }
}

// @spec APP-API-001
#[sqlx::test(migrations = "src/db/migrations")]
async fn the_log_is_newest_first_by_date_then_id(pool: PgPool) {
    let lawn_id = lawn(&pool).await;
    let a = store(
        &pool,
        &entry(lawn_id, ApplicationType::Fertilizer, "2026-05-01", "A"),
    )
    .await;
    let b = store(
        &pool,
        &entry(lawn_id, ApplicationType::Fertilizer, "2026-05-03", "B"),
    )
    .await;
    let c = store(
        &pool,
        &entry(lawn_id, ApplicationType::Fertilizer, "2026-05-03", "C"),
    )
    .await;
    let state = state(&pool).await;

    let ids: Vec<_> = list(&state, query(None, None, None))
        .await
        .iter()
        .map(|app| app.id.unwrap())
        .collect();
    assert_eq!(ids, vec![c, b, a]);

    let negative = list(&state, query(None, Some(1), Some(-3))).await;
    assert_eq!(negative[0].id, Some(c), "a negative offset is 0");
}

// @spec APP-API-001
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_page_is_50_by_default_and_clamped_to_1_through_200(pool: PgPool) {
    let lawn_id = lawn(&pool).await;
    store(
        &pool,
        &entry(
            lawn_id,
            ApplicationType::Fungicide,
            "2024-06-01",
            "Heritage",
        ),
    )
    .await;
    mowings(&pool, lawn_id, 205).await;
    let state = state(&pool).await;

    assert_eq!(list(&state, query(None, None, None)).await.len(), 50);
    assert_eq!(list(&state, query(None, Some(500), None)).await.len(), 200);
    assert_eq!(list(&state, query(None, Some(0), None)).await.len(), 1);
    assert_eq!(list(&state, query(None, Some(-5), None)).await.len(), 1);

    // The oldest entry is a fungicide behind 205 mowings: the filter runs before paging.
    let fungicides = list(&state, query(Some("Fungicide"), Some(1), None)).await;
    assert_eq!(fungicides.len(), 1);
    assert_eq!(fungicides[0].product_name.as_deref(), Some("Heritage"));
}

// @spec APP-API-002
#[sqlx::test(migrations = "src/db/migrations")]
async fn an_unknown_type_filter_is_a_400(pool: PgPool) {
    lawn(&pool).await;
    let state = state(&pool).await;
    let err = list_applications(
        State(state.clone()),
        Query(query(Some("spray"), None, None)),
    )
    .await
    .unwrap_err();
    assert_eq!(reply(err).await.0, StatusCode::BAD_REQUEST);
    for lenient in ["pre-emergent", "GRUB CONTROL", "Plant-Fertilizer"] {
        assert!(
            list_applications(
                State(state.clone()),
                Query(query(Some(lenient), None, None))
            )
            .await
            .is_ok(),
            "{lenient}"
        );
    }
}

// @spec APP-API-008
#[sqlx::test(migrations = "src/db/migrations")]
async fn without_a_lawn_profile_the_log_is_not_found(pool: PgPool) {
    let state = state(&pool).await;
    let err = list_applications(State(state.clone()), Query(query(None, None, None)))
        .await
        .unwrap_err();
    assert_eq!(reply(err).await.0, StatusCode::NOT_FOUND);

    let err = create_application(State(state), Json(request("Mowing", "2026-05-01")))
        .await
        .unwrap_err();
    assert_eq!(reply(err).await.0, StatusCode::NOT_FOUND);
}

/// Rewrites a stored entry's dates as only someone with the database could.
async fn redate(pool: &PgPool, id: i64, date: &str, follow_up: &str) {
    sqlx::query(
        "UPDATE applications SET application_date = $2::date, follow_up_date = $3::date WHERE id = $1",
    )
    .bind(id)
    .bind(date)
    .bind(follow_up)
    .execute(pool)
    .await
    .unwrap();
}

fn day(y: i32, m: u32, d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

// @spec APP-LOG-013
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_stored_date_outside_the_window_is_read_as_the_nearest_date_inside(pool: PgPool) {
    let lawn_id = lawn(&pool).await;
    let state = state(&pool).await;
    let ordinary = store(
        &pool,
        &entry(lawn_id, ApplicationType::Mowing, "2026-05-01", ""),
    )
    .await;
    let late = store(
        &pool,
        &entry(
            lawn_id,
            ApplicationType::Fungicide,
            "2026-05-02",
            "Heritage",
        ),
    )
    .await;
    let later = store(
        &pool,
        &entry(lawn_id, ApplicationType::Fungicide, "2026-05-03", "Eagle"),
    )
    .await;
    let early = store(
        &pool,
        &entry(lawn_id, ApplicationType::Fertilizer, "2026-05-04", "Milo"),
    )
    .await;
    // The calendar type's last day, a day PostgreSQL holds and the calendar type cannot,
    // and a day before the window.
    redate(&pool, late, "262142-12-31", "262142-12-31").await;
    redate(&pool, later, "300000-01-01", "infinity").await;
    redate(&pool, early, "0001-01-01", "0001-01-02").await;

    let listed = list(&state, query(None, None, None)).await;
    let dates = |id: i64| {
        let app = listed
            .iter()
            .find(|a| a.id == Some(id))
            .expect("the entry is still listed");
        (app.application_date, app.follow_up_date)
    };
    let last = day(2100, 12, 31);
    let first = day(2000, 1, 1);
    assert_eq!(dates(late), (last, Some(last)));
    assert_eq!(dates(later), (last, Some(last)));
    assert_eq!(dates(early), (first, Some(first)));
    assert_eq!(dates(ordinary), (day(2026, 5, 1), None));
    // Sorted by the stored date.
    let order: Vec<i64> = listed.iter().filter_map(|a| a.id).collect();
    assert_eq!(order, vec![later, late, ordinary, early]);

    // Every other read of the log returns the same.
    let one = crate::db::queries::get_application_by_id(&pool, late)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (one.application_date, one.follow_up_date),
        (last, Some(last))
    );
    let all = crate::db::queries::get_applications_for_profile(&pool, lawn_id, 1000, 0)
        .await
        .unwrap();
    assert!(
        all.iter()
            .all(|a| (first..=last).contains(&a.application_date)),
        "{all:?}"
    );
    let suggestions = crate::db::product_queries::logged_product_suggestions(&pool, lawn_id)
        .await
        .unwrap();
    assert!(
        suggestions
            .iter()
            .all(|s| (first..=last).contains(&s.last_used)),
        "{suggestions:?}"
    );
}
