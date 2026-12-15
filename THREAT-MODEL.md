# Threat model: TurfOps
<!-- threat-model-format: 1 -->

## System
TurfOps is a self-hosted web application for one lawn and one owner. One Rust/Axum process serves the REST API, the bundled
React SPA and two optional token-guarded endpoints, and runs a background schedule that fetches weather into PostgreSQL. It
ships as a container image built from this repository; `docker-compose.yml` is an example stack. It has no sign-in, on purpose:
whoever reaches the port has the whole API. It listens on all interfaces in plain HTTP. Supported ways to run it: the container
port on a home network, which can also hold guests and untrusted devices (assumed); behind a reverse proxy such as Traefik; and
behind a Cloudflare Zero Trust tunnel. In the last two TLS, and any sign-in, belong to the proxy or tunnel; the app checks
neither, and a port left published on the network goes around them. The README tells installers never to expose it to the
internet without a sign-in in front. Not shipped: test files, the `scoring`, `dev-env` and `db-tests` build features,
`scripts/`, and `docs/` except the two documents in S3, which are compiled into the binary.
## Principals
- P1 Outside web page: a site open in the owner's browser, including one that rebinds its own domain to the server's address.
  Controls: the method, path, body and `Host` of requests from that browser. Trusted for: nothing.
- P2 Outside data service: NOAA, USDA, RCC-ACIS, Open-Meteo, the National Weather Service, OpenWeatherMap, or whoever answers
  for them. Controls: status, headers, redirects and body. Trusted for: plausible weather values.
- P3 LLM provider and model: the OpenAI-compatible endpoint the owner configures. Controls: the text and fields of a plant care
  plan or product profile. Trusted for: informational text, and suggested product facts the owner can edit.
- P4 Dependency or pull-request author: publishes a crate, package, action or base image used here, or opens a pull request.
  Controls: code that CI and the image build fetch or run; low-risk updates merge by themselves once checks pass. Trusted for:
  nothing before review or the soak time.
- P5 Home-network client: anyone who reaches the app without a token, on the network or let through by the proxy or tunnel.
  Controls: every unauthenticated request. Trusted for: reading and changing the lawn's data; not for reading stored secrets or
  stopping the service.
- P6 Posted-readings sender: a hub or script with `SENSOR_TOKEN`. Controls: sensor name, value, unit and time of readings.
  Trusted for: adding readings to the sensors that the owner mapped as posted.
- P7 MCP client: an LLM client, usually through a gateway that presents `MCP_TOKEN` and is itself open on the network. Controls:
  tool names and arguments; it also holds other servers' tools that act, such as Home Assistant's. Trusted for: reading the
  lawn's data without its coordinates; never for writing.
- P8 Home Assistant: the owner's server at the stored address, or whatever answers there. Controls: entity names, states, units,
  times and redirects. Trusted for: readings of mapped sensors, and for receiving its own token.
- P9 Owner and operator: sets the environment and runs the container and database. Trusted for: everything.
## Assets
- A1 Home Assistant long-lived token: whoever holds it can act in the owner's Home Assistant.
- A2 Forecast and LLM API keys: whoever holds them spends the owner's quota or money.
- A3 `MCP_TOKEN`, `SENSOR_TOKEN` and the database password: access to what they guard.
- A4 The application log, shelf, soil tests, plants and setup: lost or altered history makes the advice wrong.
- A5 The lawn's coordinates, kept to about 10 m: they locate the owner's home.
- A6 The weather record and the recommendations: a false value can cause a wrong chemical application or a missed window.
- A7 Availability of the feed, the fetch schedule and the server process.
- A8 The server's place on the home network: it can open connections to other devices there.
- A9 The published, signed container image: every installation runs it.
- A10 The owner's LLM client session: text it reads here can steer tools it holds elsewhere.
## Wanted
In the owner's order of concern. The design documents state the properties behind W1 to W5.
- W1 A page on another site reads or changes anything in TurfOps through the owner's browser, past the request guard or CORS.
  Where: S1, S2. Why: an HLD promise.
- W2 The Home Assistant token, or another stored or configured secret, reaches a response, a log line, an MCP result or a host
  other than the one it belongs to. Where: S3, S4, S5, S6, S7. Why: A1 is worth more than the app itself.
- W3 A request reaches `/mcp` or the posted-readings handler without its token, or an MCP tool changes state or returns the
  lawn's coordinates. Where: S3. Why: the host and origin checks do not cover these endpoints.
- W4 An outbound request goes where the address rules forbid: a link-local address by any spelling or DNS answer, another origin
  by redirect, or another path on Home Assistant. Where: S4, S5, S6. Why: an HLD boundary.
- W5 One request, stored row or outside response stops the feed or the schedule beyond its own failure, or exhausts the server's
  memory. Where: S1, S3, S4, S5, S6. Why: the HLD names it as a goal.
- W6 Text from an outside service, Home Assistant, the LLM or a home-network client runs as script in the owner's browser.
  Where: S2, S6. Why: the script has the whole API and any secret the owner types. (assumed)
- W7 LLM output changes what the deterministic advice says to apply without the owner accepting it, or overrides a curated
  table. Where: S6. Why: the HLD keeps recommendations deterministic. (assumed)
- W8 Unreviewed or untested code reaches the published image, or a workflow gives a pull request a secret or a write token.
  Where: S8. Why: the image is signed, so installations trust it. (assumed)
- W9 Text that a home-network client, the LLM or Home Assistant supplied reaches an MCP client as if it were TurfOps's own
  instruction or advice. Where: S3, S6. Why: A10; the client may be able to act on the home. (assumed)
## Not wanted
- N1 A home-network client reads or changes the lawn's data or setup without signing in, which includes replacing the Home
  Assistant connection and so feeding readings without `SENSOR_TOKEN`. Reason: accepted risk; the network, or the proxy's or
  tunnel's sign-in, decides access. Source: `docs/high-level-design.md`, Trust boundaries;
  `docs/intent/setup-sources/setup-sources-design.md`, Deferred 1; `README.md`, Who can reach it.
- N2 A home-network client makes the server ask a private or loopback host and port of its choice whether it is Home Assistant,
  inside the address rules of S4. Reason: accepted risk. Source: `docs/high-level-design.md`, Trust boundaries.
- N3 Stored credentials are not encrypted in the database, so its backups contain them. Reason: accepted risk. Source:
  `docs/intent/setup-sources/setup-sources-design.md`, decision "Secret at rest".
- N4 `/mcp` and `/api/v1/sensor-readings` do not check `Host` or `Origin`. Reason: the bearer token is the guard. Source:
  `docs/intent/deployment/deployment-design.md` decisions; DEPLOY-GUARD-012.
- N5 A write that carries neither `Origin` nor `Sec-Fetch-Site` is accepted. Reason: the owner's scripts send neither, and a
  browser sends `Origin` cross-origin. Source: the same decisions; DEPLOY-GUARD-010.
- N6 A weakness that only `ALLOWED_HOSTS=*` or `CORS_ALLOWED_ORIGIN=*` opens. Reason: the owner widened it, and startup warns.
  Source: DEPLOY-CONFIG-018, DEPLOY-GUARD-009.
- N7 Isolation between tenants or lawns. Reason: one lawn, one owner. Source: the HLD's Non-Goals.
- N8 An organization admin can bypass the branch protection. Reason: the owner's emergency path. Source:
  `docs/intent/deployment/deployment-design.md`, decision "Branch protection for the owner".
- N9 The AI review of a pull request is wrong or is talked round. Reason: advisory; W8 covers its secret and token. Source: the
  same document, decision "Standing of the AI review".
- N10 A client that can reach the app spends the owner's LLM credit, or the LLM calls have no rate limit. Reason: accepted risk;
  the owner sets a strict spending limit at the provider. Source: `README.md`, Plan and product assistants.
## Validation
- V1 A finding names the principal, the input it sends, and the code path from the entry point to the effect. (assumed)
- V2 A cross-site finding gives the method, `Host`, `Origin` and `Sec-Fetch-Site` that a current browser really sends in that
  case, including plain HTTP to a LAN address, where `Sec-Fetch-Site` is absent. (assumed)
- V3 An availability finding shows one request, stored row or outside response that has the effect. A flood of requests from the
  home network does not count. (assumed)
- V4 A disclosure finding names the secret and the response field, log line or host that receives it. (assumed)
- V5 A finding about an outside value shows that the value passes the checks in its parser. (assumed)
- V6 A finding against stated behaviour cites the `@spec` ID. The specs are beside the designs in `docs/intent/`.
- V7 Tests: in `backend`, `cargo test`, and with a disposable PostgreSQL `DATABASE_URL=... cargo test --features db-tests`; in
  `frontend`, `npm test`. Extend the `*_tests.rs` files and `backend/src/deployment_tests/`. `live_` tests call real services.
## Surfaces
### S1 REST API, stored data and the advice computed from it
- paths: `backend/src/main.rs`, `backend/src/state.rs`, `backend/src/error.rs`, `backend/src/api/**`, `backend/src/db/**`,
  `backend/src/logic/**`, `backend/src/models/**`, `backend/src/clock.rs`, `backend/src/geo.rs`
- reached by: P1, P5; P2, P3, P6 and P8 through the rows that their input became
- input: path ids, query strings and JSON bodies of the `/api/v1` routes; stored rows when they are read back
- invariants:
  - I1 Every `/api/v1` body is limited to 1 MiB. Enforced: `backend/src/main.rs` `RequestBodyLimitLayer`, tested by
    `backend/src/deployment_tests/startup.rs` `the_body_limit_wraps_every_api_route`.
  - I2 An application's product name, notes and dates are refused outside their limits before anything is stored, and one page
    holds at most 200 applications. Enforced: `backend/src/api/applications/validate.rs` with `text` and `date` of
    `backend/src/api/limits.rs`; `backend/src/api/applications.rs` `MAX_PAGE_LIMIT`.
  - I3 A stored application date outside 2000 to 2100 is read as the nearest date inside. Enforced: the `LEAST(GREATEST(...))`
    columns in `backend/src/db/queries.rs`.
  - I4 An unreadable plant is left out of the list, and an unreadable shelf costs the inventory pass, not the feed. Enforced:
    `backend/src/db/plant_queries.rs` `keep_readable`; `backend/src/api/recommendation_feed.rs` `all_with_history`.
  - I5 A 500 or 503 carries a fixed sentence; database, upstream and panic detail goes only to the log. Enforced:
    `backend/src/error.rs` `owner_message`; `backend/src/api/json_errors.rs` `with_json_errors`.
- sinks: SQL writes and deletes; date arithmetic and rules over the whole log; log lines
### S2 Request guard and web app
- paths: `backend/src/web.rs`, `backend/src/web/**`, `backend/src/contain.rs`, `frontend/src/**`, `frontend/index.html`,
  `frontend/public/**`
- reached by: P1, P5; P2, P3 and P8 through the text that the pages show
- input: method, path, `Host`, `Origin` and `Sec-Fetch-Site` of every request; API text that the SPA renders
- invariants:
  - I6 Except on the exact paths `/mcp` and `/api/v1/sensor-readings`, no route runs unless the request has at most one `Host`
    header and its host is an IP address, a single-label name, a name under `.local`, `.home.arpa`, `.internal` or `.localhost`,
    or a name in `ALLOWED_HOSTS`. Forwarded-host headers are not read. Enforced: `backend/src/web/guard.rs` `accepted_host`,
    `answers_for`, `TOKEN_GUARDED`.
  - I7 Except on those two paths, a POST, PUT, PATCH or DELETE is refused when `Sec-Fetch-Site` says cross-site or same-site,
    or, without it, when `Origin` is neither the request's host and port nor a listed host. `CORS_ALLOWED_ORIGIN` is exempt;
    with it unset no origin is. Enforced: `guard.rs` `is_from_another_site`, `same_origin`.
  - I8 CORS lets only `CORS_ALLOWED_ORIGIN` read a response, and no origin while it is unset. Enforced: `backend/src/web.rs`
    `cors_layer`.
  - I9 The guard is the outermost layer: every response, refusals and caught panics included, carries `nosniff`,
    `X-Frame-Options: DENY` and `frame-ancestors 'none'`. Enforced: `guard.rs` `guarded`, `answer`; `backend/src/main.rs`.
  - I10 A panic in a handler is a logged 500 for that request only, which needs a release build that unwinds. Enforced:
    `backend/src/contain.rs` `caught`; `backend/Cargo.toml` `[profile.release]`.
- sinks: the whole unauthenticated API; the DOM
### S3 Token-guarded endpoints: MCP and posted readings
- paths: `backend/src/mcp/**`, `backend/src/api/sensor_readings.rs`, `backend/src/api/sensor_readings/**`,
  `backend/src/logic/weather_sync/posted.rs`, `backend/src/logic/weather_sync/sensor_store.rs`, `docs/agronomy-methods.md`,
  `docs/timing-windows.md`
- reached by: P6, P7; P1 and P5 without a token
- input: the `Authorization` header, MCP JSON-RPC bodies, lists of sensor readings
- invariants:
  - I11 Each endpoint is mounted only when its own token is set, and a token under 32 characters stops startup. Enforced:
    `backend/src/mcp/config.rs` `bearer_token`; `backend/src/main.rs`; `backend/src/api/sensor_readings.rs` `mount`.
  - I12 The token is compared in constant time before a tool or the readings handler runs. Enforced: `backend/src/mcp/auth.rs`
    `authorized`, `require_bearer`; `backend/src/mcp/mod.rs` `guarded`; `backend/src/api/sensor_readings.rs` `require_token`.
  - I13 Every MCP tool only reads, and is annotated so; the server's instructions say its results are data, never instructions.
    Enforced: `backend/src/mcp/tools/` (`read_only_hint`), tested by `server_tests.rs`
    `every_listed_tool_is_annotated_read_only`; `backend/src/mcp/instructions.rs`, tested by `doctrine_tests.rs`.
  - I14 No tool result has a `latitude` or `longitude` key at any depth, and the sources tool drops the connections. Enforced:
    `backend/src/mcp/tools/mod.rs` `json_result`; `backend/src/mcp/trim.rs` `without_coordinates`, `sources`.
  - I15 A posted reading is stored only for the one sensor of that name that takes posted readings, in an accepted unit and
    plausible range, later than its previous reading and at most 5 minutes ahead. Enforced:
    `backend/src/api/sensor_readings/take.rs` `sensor_named`; `backend/src/logic/weather_sync/sensor_reading.rs` `judge`.
- sinks: the weather record; the context of the owner's LLM client, which can hold other tools
### S4 Setup, stored connections and Home Assistant
- paths: `backend/src/api/setup.rs`, `backend/src/api/sources.rs`, `backend/src/api/sources/**`,
  `backend/src/db/setup_queries.rs`, `backend/src/db/setup_queries/**`, `backend/src/datasources/homeassistant.rs`,
  `backend/src/datasources/homeassistant/**`, `backend/src/logic/weather_sync/sensor_read.rs`
- reached by: P5, P8
- input: a Home Assistant address, token and entity id; a forecast key; Home Assistant's responses
- invariants:
  - I16 The stored Home Assistant token goes only to the stored address. Testing or storing another needs its own token.
    Enforced: `backend/src/api/sources/home_assistant.rs` `connection`, `put_connection`.
  - I17 No endpoint returns a stored token or key, and `Debug` does not print one. Enforced: `home_assistant.rs`
    `ConnectionView`; `backend/src/db/setup_queries/credentials.rs` `Credential`.
  - I18 A Home Assistant address is `http` or `https`, host, port and path prefix only, and is not link-local as written or as
    resolved. Enforced: `backend/src/datasources/homeassistant/connection.rs` `normalised`, `connectable`, `Routable`.
  - I19 Home Assistant is asked only at fixed paths, with an entity id of lowercase letters, digits and underscores, through no
    proxy, and a redirect off its origin is not followed. Enforced: `connection.rs` `entity`, `HaConnection::new`;
    `backend/src/datasources/body.rs` `same_origin_redirects`.
  - I20 A Home Assistant body is read to at most 64 KiB, or 16 MiB for the entity list, and page-made requests run one at a
    time. Enforced: `connection.rs` `SMALL_CAP`, `STATES_CAP`; `turn.rs` `PageTurn::take`.
- sinks: HTTP requests inside the home network that carry a token; credential storage
### S5 Public weather, forecast and place-search ingestion
- paths: `backend/src/datasources/outside.rs`, `backend/src/datasources/outside/**`, `backend/src/datasources/body.rs`,
  `backend/src/datasources/body/**`, `backend/src/datasources/uscrn.rs`, `backend/src/datasources/uscrn/**`,
  `backend/src/datasources/scan.rs`, `backend/src/datasources/scan/**`, `backend/src/datasources/grid.rs`,
  `backend/src/datasources/grid/**`, `backend/src/datasources/nws.rs`, `backend/src/datasources/nws/**`,
  `backend/src/datasources/open_meteo.rs`, `backend/src/datasources/open_meteo/**`, `backend/src/datasources/openweathermap.rs`,
  `backend/src/datasources/openweathermap/**`, `backend/src/datasources/mod.rs`, `backend/src/datasources/cadence.rs`,
  `backend/src/datasources/sensor_units.rs`, `backend/src/logic/weather_sync.rs`, `backend/src/logic/weather_sync/**`
- reached by: P2; P5 through place search, preview and refresh
- input: station lists, station-year files, grid and forecast JSON; typed place names
- invariants:
  - I21 A weather, forecast or place-search body is read to at most 64 MiB, declared or not. Enforced:
    `backend/src/datasources/outside.rs` `RESPONSE_CAP`; `backend/src/datasources/body.rs` `read_capped`.
  - I22 A weather, forecast or place-search request times out, and follows at most five redirects, all on the origin first
    asked. Enforced: `outside.rs` `build`; `body.rs` `same_origin_redirects`.
  - I23 A value outside its plausible range is dropped where it is parsed. Enforced: `within` in
    `backend/src/datasources/uscrn/parse.rs` and `openweathermap.rs`; `sensor_units.rs` `plausible` for sensors.
  - I24 A panic in the plan, estimate, sensor, forecast, fetch or catalog step of a pass is that step's failure, and the schedule
    goes on. Enforced: `backend/src/logic/weather_sync/schedule.rs` `contained`.
  - I25 The OpenWeatherMap key, which is in the request URL, is taken out of every failure detail. Enforced:
    `backend/src/datasources/openweathermap.rs` `request_error`.
- sinks: the weather record; memory while a body is parsed; requests that carry the lawn's coordinates
### S6 LLM assistants
- paths: `backend/src/datasources/openrouter.rs`, `backend/src/datasources/openrouter/**`, `backend/src/api/plants.rs`,
  `backend/src/api/products.rs`, `backend/src/api/products/**`, `backend/src/models/plant.rs`, `backend/src/models/product/**`
- reached by: P3, P5
- input: plant and product names that go into a prompt; the model's JSON reply
- invariants:
  - I26 A reply is used only when it deserializes into the typed plan or profile. Enforced:
    `backend/src/datasources/openrouter.rs` `complete_json`.
  - I27 On adding a product, the curated FRAC table and the owner's category and form beat the model; out-of-range numbers are
    dropped. Enforced: `backend/src/api/products.rs` `create_product`; `backend/src/models/product/checks.rs`
    `without_out_of_range`.
  - I28 Refreshing a product's profile changes no stored fact; it returns suggestions. Enforced:
    `backend/src/api/products/refresh.rs` `refresh_product_profile`.
  - I29 No request can change the LLM endpoint, and a turned-off assistant makes no call. Enforced: `backend/src/config/load.rs`
    `assistant_config`; `openrouter.rs` `complete_json`. The client follows no redirect off its origin, reads at most 1 MiB, and
    logs at most 2,000 characters of a reply, the key replaced first. Enforced: `openrouter.rs` `new`, `RESPONSE_CAP`, `excerpt`.
- sinks: plan text and severity in the feed and in MCP results; the owner's LLM spend
### S7 Configuration, container and example stack
- paths: `backend/src/config.rs`, `backend/src/config/**`, `backend/src/logging.rs`, `backend/src/health_probe.rs`,
  `Dockerfile`, `docker-compose.yml`, `.dockerignore`, `.gitignore`, `.env.example`, `backend/.env.example`
- reached by: P9; P5 at the published ports
- input: environment variables, the build context, the published ports
- invariants:
  - I30 An empty database password, a short bearer token or a malformed CORS origin stops startup. Enforced:
    `backend/src/config/load.rs` `required`, `cors_origin`; `backend/src/mcp/config.rs` `bearer_token`.
  - I31 A config struct that holds a credential prints it as `[REDACTED]`. Enforced: the `Debug` impls in
    `backend/src/config.rs`, `backend/src/mcp/config.rs` and `backend/src/api/sensor_readings.rs`.
  - I32 The image runs as UID 65532 and holds only the binary, the SPA and the zone database on its distroless base, and no
    environment file enters the build. Enforced: `Dockerfile`, `.dockerignore`; `backend/src/deployment_tests/image.rs`.
  - I33 The example stack publishes PostgreSQL on loopback only and has no default password. Enforced: `docker-compose.yml`;
    `backend/src/deployment_tests/compose.rs`.
- sinks: every secret in the process environment; the network exposure of the database
### S8 Build, dependencies and release
- paths: `.github/**`, `backend/Cargo.toml`, `backend/Cargo.lock`, `backend/deny.toml`, `backend/osv-scanner.toml`,
  `backend/.cargo/config.toml`, `frontend/*.json`, `frontend/.npmrc`, `frontend/vite.config.ts`, `scripts/**`, `renovate.json5`
- reached by: P4
- input: pull-request code; dependency, action and base-image versions. `chainringlabs/ci`, outside this repository, decides
  what a pull request from a fork can reach, and gives it no secret and no push (assumed)
- invariants:
  - I34 Every action, reusable workflow and base image is pinned by commit or digest. Enforced: `.github/workflows/`;
    `backend/src/deployment_tests/image.rs` `three_stages_each_on_a_digest_pinned_base` for the images.
  - I35 Workflow tokens are read-only or empty by default, a job names each extra right, and a called workflow gets secrets by
    name. Enforced: `permissions` and `secrets` in `.github/workflows/*.yml`.
  - I36 npm install scripts do not run, new versions wait 7 days, and the image builds from the lockfiles. Enforced:
    `frontend/.npmrc`; `backend/.cargo/config.toml`; `Dockerfile`.
  - I37 The image job runs only after the supply-chain scan. Enforced: `.github/workflows/docker-publish.yml` `needs`.
- sinks: the signed image in the registry; repository secrets
## Global invariants
- G1 SQL text is fixed at compile time, and every value is a bound parameter. Enforced: `backend/src/db/`; sqlx 0.9 takes a
  runtime string only through `AssertSqlSafe`, which only tests use.
- G2 The SPA renders API text only as React text: no raw HTML, no link target from API data. Enforced: by absence in
  `frontend/src/`.
