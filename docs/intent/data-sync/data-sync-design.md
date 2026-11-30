---
parent: high-level-design
prefix: SYNC
---

# Data Sync

## Context and Design Philosophy

Data Sync keeps the weather record current and turns it into the one picture of present conditions that everything else reasons from. It owns three things: the **fetch schedule** (the background task that calls each source client when its data is due and writes the result to the weather record), the **summary** (`EnvironmentalSummary`: current reading, 7-day aggregates, trend, GDD year-to-date, forecast, each with its basis), and the application's shared runtime state (`AppState`), including the memo of the 15-year climate record and the source status shown on the dashboard and the health endpoint.

Four HLD commitments shape it:

- **The record keeps itself current.** Sources are fetched on their own publishing rhythm whether or not anyone is looking, so a page never waits on a download and the owner's sensors build a history between visits.
- **Polite fetching.** Nothing is requested more often than its source publishes, a failing source is retried on a lengthening interval, and one installation's whole traffic to outside hosts is on the order of a hundred requests a day.
- **Graceful degradation.** Losing one source removes only what depends on it. A failed fetch is logged and absorbed; the record keeps answering from what it holds, and the summary falls to the next basis or leaves a field empty.
- **Withhold rather than invent.** A value too old to describe the present is not presented as current, whatever its source.

Weather sources own what a fetch returns and how often a source has something new. The weather record owns what is stored, which fetches are due, and which source speaks for an input. Data Sync owns *when* a due fetch runs, what happens when it fails, how old a value may be and still be called current, and the assembly of the summary.

## Boundaries

| Neighbor (HLD component) | Direction | Contract at the boundary |
|---|---|---|
| Weather data access: sources | consumed | Each client's fetch for a station or point and span, returning rows in the record's units or an outage; each client's stated cadence |
| Weather data access: record | consumed | `due(now)` → the fetches that are due; the write of a fetch's rows and outcome; `fetch_summary(now)`, `fetch_gdd_ytd(today)`; `status()` |
| Agronomic rules, Recommendation feed, Disease risk, Timing windows, Seasonal plan, Soil-temperature outlook, MCP server | consumers | Receive a cloned `EnvironmentalSummary` from `summary()`. Fields may be `None` at any time; consumers must degrade, not fail. They read the record's other contracts directly, not through Data Sync |
| Timing windows | consumer of `AppState.climate_cache` | Owns what the climate record contains, the accessor and the data note shown when the record comes from the last good read. Data Sync owns the slot and its memo contract |
| Setup and sources (web UI) | consumer and trigger | Reads source status and backfill progress; a change it makes to the location, a pinned station or a sensor mapping wakes the schedule |
| Web UI | consumer | Renders `last_updated`, the stale-soil banner (from the summary's `soil_stale` flag; the UI applies no age limit of its own), the source status, and the Environmental page's refresh button |

## Runtime State (`AppState`)

`AppState` (`backend/src/state.rs`) is the Axum state cloned into every handler and the MCP server. All members are cheap clones.

| Field | Purpose |
|---|---|
| `pool` | The application database, which holds the weather record |
| `rules_engine` | Stateless rules, built once |
| `sync` | The summary service: the memoized summary and the latest forecast |
| `schedule` | A handle to the fetch schedule: wake it, read what it is doing |
| `openrouter` | LLM client when configured |
| `climate_cache` | 1 h memo of the multi-year climate record, with when its read completed |
| `mcp_enabled` | Whether `/mcp` is mounted; reported by the health check |
| `clock` | The lawn's clock, in the timezone of the lawn's location; every handler's "today". Replaced when the location's timezone changes |

### Climate-record memo contract

The memo is a single slot shared by every caller of `api::timing::climate_record` (timing windows, the seasonal plan's timing activities, and the MCP `weather_history` tool).

- **Key:** none; one record per process. The slot is emptied when the basis plan changes.
- **TTL:** 1 h, measured from when the read completed.
- **Hit:** checked under the read lock; a fresh entry is returned as a shared `Arc`.
- **Miss:** the record is read with no lock held; the result is stored under a short write lock. Concurrent misses each read and the last writer wins.
- **Failure:** a failed re-read is not memoized and leaves the slot unchanged. While the slot's record was read less than 24 h ago the accessor serves it, marked as coming from the last good read, and Timing windows adds a data note. Only when the slot is empty or its record is 24 h old or more does the error reach the caller.
- **Lifetime:** in memory only, empty at startup.

## The Fetch Schedule

One background task, started once the database is reachable and the migrations have run.

**The loop.** Once a minute, and at once when woken, the task asks the record what is due and runs those fetches. Each fetch is one call to a source client; its rows and its outcome are written to the record before the next begins. The task holds no lock on the summary while it fetches.

**Order.** Due fetches run in this order, so the present is never queued behind history:

1. The owner's sensors (Home Assistant entities).
2. The forecast.
3. Current hourly data: the stations in the basis plan and the hourly analysis.
4. Current daily data: the grid at the lawn's point, then at the calibration points; calibration stations.
5. Backfill, newest year first; within a year, the lawn's own sources before calibration sources.

After each backfill fetch the task returns to the top of the list, so backfill never delays a current fetch by more than one request.

**Each pass** first brings the plan in line with what it is built from (the location, the catalog, the lawn's elevation) and the soil estimate with the rows it rests on: at once on a new plan, at most hourly while history is still arriving. Then it runs every current fetch that is due and one backfill fetch, and starts over at once while backfill remains.

**Rhythm.** A product is due when its source's cadence says there may be something new: hourly for stations, the analysis and the forecast; daily for the grids; every 5 minutes for Home Assistant. Hourly and daily fetches run at a minute offset chosen at random when the installation is first set up and kept thereafter, so installations do not all call a public host at the top of the hour.

**The forecast.** Fetched from the chosen provider for the lawn's location, right after the owner's sensors in a pass: at once on a start and whenever the chosen provider or OpenWeatherMap's stored key changes, then hourly at the installation's minute. OpenWeatherMap's key is the one stored in the app; no setting supplies a key or a point. A provider that needs a key it does not have is not asked, no other provider is asked in its place, and the reason is its status. A failed fetch is retried like any other (5 minutes, 15, then hourly) and keeps the forecast already held, which the summary serves until it is 6 hours old. The newest forecast and its **status** (the chosen provider, when the forecast held was fetched, and why the latest fetch failed or could not be made) are held in memory for the summary and every place that shows source status; a change of provider discards the forecast held, since it is another provider's, and a restart fetches it again in its first pass. Pages never fetch the forecast themselves. The first forecast fetched after a start, after a failure or after a change of provider is logged at INFO with the provider and the days it covers; later fetches at DEBUG.

**The owner's sensors.** While a Home Assistant connection is stored and at least one Home Assistant sensor is mapped, each pass starts by reading those sensors, once 5 minutes have passed since the last read. The read does not wait for the installation's minute: Home Assistant is the owner's own, so there is no public host to spread load across. Each sensor's outcome is recorded against its own source, so the Sources page shows a sensor that is unavailable, not found or in a unit its input does not accept beside the ones that read. Home Assistant not answering, or refusing the token, is a failure of every Home Assistant sensor and is retried like any other fetch. Once a day the pass also deletes sensor readings older than the 7 days the record keeps them.

**Failure.** A failed fetch is logged with the client's detail and recorded against its source and product. That product is next tried after 5 minutes, then 15, then every hour, until one succeeds. Other products of the same host are unaffected unless they fail themselves. The failure never reaches a page as an error: pages see it as source status and, in time, as an aging value.

**What it logs.** At INFO: once per start, where things stand (the minute of the hour, current fetches due, history fetches waiting); the plan being rebuilt with the stations it uses, a station list being refreshed, history starting to download with the number of fetches waiting, each piece of history fetched (source, span, rows, how many are left), history being complete, a soil-estimate fit, and sources removed after a plan change. The first sensor read that succeeds after a start or after a failed read is logged at INFO with how many sensors were read and how many readings were stored; later reads are logged at DEBUG. A routine current fetch is logged at DEBUG. A failure is logged at WARN with the client's detail.

**Catch-up.** After downtime the record's held spans are simply behind; `due(now)` reports the gap and the loop fills it in the order above. No separate catch-up mode exists.

**Waking.** A change to the location, a pinned station, a sensor mapping, the Home Assistant connection or the forecast provider wakes the task so the new plan starts filling at once.

**Refresh.** `POST /environmental/refresh` asks the task for a refresh pass: it reads the owner's sensors and fetches the forecast whatever their rhythm, and runs every current fetch the record reports due without waiting for the installation's minute. A refresh asked within a minute of the last one asks for nothing. The request waits up to 20 seconds for that pass to finish, then returns the summary assembled afresh. The record decides what is due: a station hour already held is not fetched again, since asking a public host for a file it has not changed would cost it a request and change nothing. What the owner usually wants from the button, their just-fixed sensor and a new forecast, is always fetched.

**Stopping.** On shutdown the task starts no other fetch. The process waits five seconds for the fetch in progress and then exits; what that fetch would have written is fetched again at next start. An interrupted backfill resumes from the record's held spans at next start.

**Nothing to do.** With no location set the plan is empty, nothing is due, and the task makes no requests.

**One process.** The schedule assumes a single running instance. A second instance against the same database would repeat fetches; the record's upserts make that harmless but it doubles the traffic, and it is not a supported arrangement.

**Faults.** A pass is a sequence of steps: rebuilding the plan, keeping the estimate, each station-list refresh, the sensor read, the forecast fetch and each record fetch. Each step runs so that a panic inside it (a parser meeting a value it cannot represent, for instance) is caught there, logged at ERROR, and counted as that step failing; the pass goes on to the next step, except that a fault while rebuilding the plan ends the pass, since nothing after it can be trusted to know what is due. What a caught fault leaves behind is what a failure of that step leaves:

- A record fetch: the schedule writes the source's outcome as failed with "TurfOps hit an internal fault reading this source. The details are in the server log.", and the source is retried on the lengthening interval.
- The sensor read: every mapped Home Assistant sensor's outcome is that same failure, and the read is next tried at its usual 5 minutes.
- The forecast fetch: the forecast's `last_error` is that sentence, and its own retry steps (5, 15, then 60 minutes) apply.
- The estimate or a station-list refresh: tried again on the next pass that would have run it.

A pass in which any step faulted is a faulted pass. It still counts as a finished pass: the pass counter advances and a waiting `POST /environmental/refresh` is released. A step that faults on every pass therefore costs its own work and one ERROR line a pass, and every other step still runs. Nothing a source sends can end the schedule.

### What a day costs

For a lawn with a soil station, steady state:

| Host | Requests a day |
|---|---|
| NOAA (one or two station files hourly, five calibration files daily) | About 30 to 55, most answered "not modified" |
| RCC-ACIS (the lawn's point and five calibration points) | About 6 |
| Open-Meteo (analysis and forecast together) | 24 |
| USDA (a SCAN station, where one is in the plan) | 24 |
| Home Assistant (local) | 288 |

The first start adds the backfill: about 15 hourly files per basis station, 15 daily files per calibration station, and 15 requests per grid point, one for each year.

## The Summary

`summary()` returns the `EnvironmentalSummary`. It is assembled from the record and memoized for one minute; within that minute callers receive the stored copy with no database read. A change of basis plan and a completed current fetch both discard the memo: the schedule counts its passes that fetched current data or rebuilt the plan, and a memo assembled before the latest such pass is not reused. Data sync makes no outside request of its own: the owner's sensors, the stations and the forecast all reach it through the record and the schedule.

Assembly, in order:

1. **The record's summary.** `fetch_summary(now)` gives the live reading (each input's newest value from the source that speaks for it, with its basis and stamp), the 7-day means of 10 cm soil, air and humidity, the 7-day rain total and the soil trend.
2. **Age limits.** The record offers each input's best source; Data Sync says how old that source's newest value may be and still be current:

   | Kind of source | Current while no older than |
   |---|---|
   | Owner's sensor: air temperature, humidity | 1 hour |
   | Owner's sensor: soil temperature, soil moisture | 6 hours |
   | Owner's sensor: rain | No limit |
   | Hourly analysis | 3 hours |
   | Station | 72 hours |
   | Daily estimate (soil estimate, grid) | 72 hours after the end of the day it is for |

   An input whose best source is past its limit takes the next source in the plan that is within its own limit. With none, the input is withheld: its current value is `None`, and the 7-day figures built on it are `None` (the soil trend `Unknown`). The record applies the limits; data sync hands it the table above.
3. **Bases.** Each current value's basis and observation time, and each 7-day figure's basis, are carried into the summary beside the numbers (the shape is the environmental views': `current_bases`, `week_bases`). An input with no source in the plan is marked as such, so a page can tell "no source here" from "no value now".
4. **Soil stamp and flag.** `soil_observed_at` is the stamp of the 10 cm soil value in use. While 10 cm soil is withheld for age it is the stamp of the newest 10 cm value any source in the plan holds, so the stale-soil notice can say since when. `soil_stale` is true exactly then: the plan has a 10 cm source and none is within its limit. Every stale-soil banner reads it.
5. **GDD.** `fetch_gdd_ytd(clock.today())` → `gdd_base50_ytd`.
6. **Forecast.** The newest forecast the schedule fetched, attached only while it is less than 6 hours old.
7. **Stamp.** `last_updated` is the time of assembly.

A read of the record that fails leaves the previous summary in place for up to 5 minutes, after which the summary is returned with the weather fields empty.

### Field provenance

| Summary field | From | Notes |
|---|---|---|
| `current.soil_temp_*_f`, `current.soil_moisture_*` | The record's live reading | Per input: sensor, then station within 50 miles, then (5 and 10 cm temperature only) the estimate. Withheld past the age limit |
| `current.ambient_temp_f`, `current.humidity_percent` | The record's live reading | Sensor, then station within 10 miles, then the hourly analysis, marked approximate |
| `current.precipitation_mm` | The record's live reading | The newest hour from a rain sensor or the hourly analysis |
| `current_bases`, `week_bases` | The record | Each basis carried through unchanged |
| `soil_observed_at`, `soil_stale` | Step 3 | |
| `soil_temp_7day_avg_f` (10 cm), `ambient_temp_7day_avg_f`, `humidity_7day_avg`, `precipitation_7day_total_mm`, `soil_temp_trend` | The record, the 7 local days ending now | Each with its basis; `None` when its input is withheld |
| `gdd_base50_ytd` | The record's resolved daily air, Jan 1 to today on the lawn's calendar | |
| `forecast` | The forecast client, via the schedule | At most an hour old when healthy; dropped at 6 hours |
| `last_updated` | Time of assembly | Not an observation time |

### API endpoints owned

| Method | Path | Behavior | Response |
|---|---|---|---|
| GET | `/api/v1/environmental` | `summary()` | `EnvironmentalSummary` |
| POST | `/api/v1/environmental/refresh` | Wakes the schedule for every current product (at most once a minute), waits up to 20 s for those fetches, then `summary()` | `EnvironmentalSummary` |
| GET | `/api/v1/health` | A 2 s database ping, source status, backfill progress, whether `/mcp` is mounted. `status` is `ok` or `degraded` on the database alone | See "Source Status" |

Neither environmental endpoint returns a source error.

## Source Status

Status is one entry per source in use, in the shape the environmental views define: id, name, kind, `ok`, last success, last failure, and the inputs it is the basis for.

- **`ok` is the outcome of the source's most recent scheduled fetch.** The schedule already calls every source at least hourly, so no separate probe runs. A source never yet fetched is reported as pending.
- **Backfill progress** is reported per source as the span held against the span wanted.
- **The forecast's status** is reported beside the sources as `forecast`: the chosen provider, when the forecast held was fetched, and the owner sentence for its latest failure, or for why the provider cannot be used. The forecast has no source in the record, so it is not one of the entries.
- **The schedule's own state** is reported on `/health` as `schedule`: `last_pass_at`, when the latest pass finished (null before the first), and `last_fault_at`, when a pass last faulted (null when none has since the start). `/health`'s `status` is `degraded` while the latest pass is a faulted one, and returns to `ok` with the first clean pass.
- Callers: `GET /api/v1/health`, `GET /api/v1/dashboard`, the Sources page and MCP `lawn_snapshot`. All read the record's `status()` and the schedule's forecast status; none makes an outside request.

## Failure and Degradation

| Failure | Effect on the summary | Recovery |
|---|---|---|
| A station stops reporting | Its inputs stay current for 72 h, then fall to the next basis (the estimate for soil temperature; nothing for soil moisture). `soil_stale` only if no basis is left | Automatic when it resumes |
| The grid cannot be reached | Daily air, rain and the estimate stay current for 72 h after their last day, then are withheld | Retried on the lengthening interval |
| The hourly analysis cannot be reached | Approximate air and humidity withheld after 3 h where no sensor or near station supplies them | As above |
| A step of a pass faults (a panic while reading a source's response, for instance) | As that step failing: a source's inputs age out as in the rows above; `/health` is `degraded` until a clean pass | Each step's own retry |
| The stored Home Assistant address does not fit the address rule (setup and sources) | The sensor read makes no request and records each Home Assistant sensor as failed with the sentence saying to enter the address again; inputs age out as below | Entering the address again |
| Home Assistant unreachable or an entity not numeric | That sensor's input falls to the next basis once its age limit passes; rain keeps its last totals | Next 5-minute read |
| The forecast provider fails | The last forecast is kept while under 6 h old | As above |
| The database cannot be read | The previous summary for up to 5 minutes, then empty weather fields | Next request |
| Backfill incomplete | The summary is unaffected: it needs only recent days | The schedule continues |
| No location set | Empty weather fields; the app directs the owner to setup | Setting a location |

## Concurrency

- **The schedule and the summary do not share a lock.** The schedule writes to the record through the pool. The summary service holds its memo behind a read-write lock that is taken for writing only to store a newly assembled summary, never across a database read or a fetch.
- **Simultaneous requests after the memo expires** may each assemble a summary; the last one stored wins. Assembly is a handful of local queries.
- **Fetches run one at a time.** The schedule is sequential, which is also what keeps it to one request at a time per host.
- **Consumers that read the record** (timing windows, disease risk, `/historical`, `/gdd`, the seasonal plan) use the pool directly and wait on nothing here.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|---|---|---|---|
| A panic during a pass | Caught per step and recorded as that step failing | Let the task end; abort the process | The schedule is one task for the life of the process, so a panic that escaped would stop every source until a restart with nothing on any page saying so. Recording it against the source uses the retry and status paths a failure already has. |
| When to fetch | A background schedule on each source's own rhythm | Fetch inside the request that needs the data; fetch on a single fixed interval | HLD decision: the models need an unbroken record, a first page after a quiet spell must not wait on downloads, and the owner's sensors need a history between visits. |
| Where the schedule runs | A task inside the application process | A separate ingester container; cron calling an endpoint | HLD: an installation is the app and its database. A second container or an external scheduler is one more thing a new owner must run. |
| Order of work | Sensors, forecast, current hourly, current daily, then backfill newest first, re-checking after each backfill request | Finish the backfill first; run everything in parallel | A first run backfills for minutes; today's conditions and this season's days should appear in the first of them. Parallel fetches would break one-at-a-time per host. |
| Fetch time within the hour | A random minute offset fixed per installation | The top of the hour | Many installations calling a public file server in the same second is the load pattern a polite client avoids. |
| When the owner's sensors are read | Every 5 minutes, first in a pass, as soon as the 5 minutes are up | On the installation's minute of the hour; on request only | The minute offset spreads load on public hosts; Home Assistant is the owner's own. An air sensor's age limit is an hour, so reading hourly would leave it at the edge of stale. |
| Retry after a failure | 5 minutes, 15 minutes, then hourly, per source and product | Retry every loop; a fixed 5 minutes; give up after N tries | A short first retry rides out a blip; hourly is no more than the normal rhythm, so a long outage costs the host nothing extra and recovery is noticed within the hour. |
| Summary assembly | Read from the record on request, memoized one minute | Rebuilt by the schedule after each fetch and held in memory; no memo | The record is local and the queries small, so a request-time read is always consistent with the record. One minute spares a dashboard load's several handlers from repeating it. |
| Age limits | Sensors by input (1 h air and humidity, 6 h soil, none for rain), 3 h hourly analysis, 72 h station and daily estimate | One limit for everything; one limit for every sensor; limits inside the record | An air sensor reports every few minutes, so an hour of silence is a fault; soil changes slowly and probes report less often; a rain gauge is silent whenever it is dry. A station legitimately trails by a day or more. How old "current" may be is a judgment about presentation, which belongs with the summary. |
| Past the age limit | Fall to the next basis in the plan, then withhold | Withhold at once | A station down for a week should hand soil temperature to the estimate, labeled as such, not blank the lawn's advice (HLD: measured where near, estimated where not). |
| 7-day figures when an input is withheld | Withheld with it | Computed from whatever days exist | Rules read them as this week's weather. |
| Forecast reuse | The last forecast while under 6 h old | Drop on the first failure; reuse indefinitely | One failed fetch should not silence every forecast rule, but a forecast older than a few hours no longer describes the coming days. |
| Source status | The outcome of the last scheduled fetch | A separate probe per source, reused for 5 minutes | Every source is already called at least hourly; a probe would be an extra request that says the same thing. |
| Where the forecast is kept | In memory, with its status, refetched on a start | A table in the record | A forecast is replaced within the hour and nothing reads a past one; a restart's first pass costs one request. |
| Forecast held across a change of provider | Discarded | Kept until the new provider answers | Kept, the advice would rest for up to 6 hours on a provider the owner has just turned away from, while the status names the new one (WX-SRC-FC-004: no provider answers in place of the chosen one). |
| Manual refresh | Wakes the schedule, at most once a minute | Fetch directly in the request; remove the button | The owner who has just fixed a sensor wants to see it. Routing it through the schedule keeps one-at-a-time per host; the floor keeps a held-down button from becoming traffic. |
| More than one instance | Not supported; harmless if it happens | A database lock electing one scheduler | A self-hosted single-owner app runs one process. The lock is machinery for a case the product does not have. |
| How the summary carries bases | Beside the numbers (`current_bases`, `week_bases`), the numbers where they were | Each number becomes a value-with-basis object | The rules, the disease and timing models and every page read the numbers; changing their type would touch all of them for no gain in what they decide. Only the pages show a basis. |
| Refresh | Sensors and forecast whatever their rhythm; record fetches when the record says they are due, not waiting for the minute | Re-fetch every current product | A station file or grid day already held does not change when asked for again; re-asking costs a public host a request for nothing. The sensors and the forecast are what change between hours. |
| Stale-soil stamp | The newest 10 cm value any source holds, while 10 cm is withheld | Empty while withheld | The notice says since when the station has been silent; an empty stamp would leave it unable to. |
| Climate-record memo | One in-memory slot, 1 h TTL, emptied when the plan changes | No memo; a stored copy | The 15-year resolve is the most expensive read and is requested by several pages; the current season must stay live. |
| Climate record when a re-read fails | Serve the last memoized record for up to 24 h, with a data note | Fail the caller once the memo expires | Fifteen years of history changes little in a day, while failing would blank the Timing page during a brief database problem. |
| Stale-soil threshold for display | Backend sends `soil_stale`; banners apply no limit of their own | Each banner compares the stamp with its own limit | One limit in one place: the banner and the withholding cannot drift apart. |

## Open Questions & Future Decisions

### Deferred

1. **Sub-hourly station data.** USCRN publishes 5-minute soil values; the schedule fetches hourly files only.
2. **A fetch that always fails for one station-year** (a corrupt file upstream) is retried hourly without end. Nothing marks a span as unobtainable.
3. **Refresh waits up to 20 s.** A slow source makes the Refresh button slow; the page could instead return at once and poll.
4. **No single-flight for the climate record or the summary.** Concurrent misses each read.
5. **The clock can change while a request is in flight** when the owner changes the location; that request finishes on the old calendar.

## References

- `docs/high-level-design.md`: the scheduled-fetch decision, polite fetching, graceful degradation.
- `docs/intent/weather-data/weather-record/`: `due`, `status`, the summary contracts, the basis plan.
- `docs/intent/weather-data/weather-sources/`: the clients and their cadences.
- `docs/intent/weather-data/environmental-views/`: the source-status shape and the banners.
- `docs/intent/timing-windows/`: the climate record's content and its data note.
- Code: `backend/src/logic/data_sync.rs` and `backend/src/logic/data_sync/` (the summary service and its age rules), `backend/src/state.rs`, `backend/src/api/{environmental,health}.rs`, `backend/src/api/timing/memo.rs`, `backend/src/models/environmental.rs`.
