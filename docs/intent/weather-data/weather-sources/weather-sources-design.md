---
parent: weather-data
prefix: WX-SRC
---

# Weather Sources

## Context and Design Philosophy

This leaf owns the clients that bring conditions into TurfOps: one per outside source. A client
knows one source's transport, format, units, sentinels, quality flags, publishing rhythm and
terms of use, and nothing about the lawn. It answers "what does this source say for this
station or point over this span" in the weather record's units. Data sync decides when a
client is called; the record stores what it returns and decides which source speaks.

The forecast is the one thing not stored in the record: this leaf also owns `WeatherForecast`
and its day-level helpers.

Principles:

- **Every required source is free and keyless** (HLD). A source that needs a key is optional
  and off without one.
- **Normalize at the door.** A client hands over °F, mm, percent and fractions, UTC instants,
  and no sentinels. Nothing downstream interprets a source's native format.
- **A polite guest.** Each client asks for the least the source can serve, no more often than
  the source publishes, identifies the application by name, and sends nothing about the owner
  beyond the coordinates a point query requires.
- **A source that fails says so and writes nothing.** A partial or unparseable response is an
  outage, never a short success.

## Sources

| Source | Client supplies | Transport | Grain at the source | Required |
|---|---|---|---|---|
| NOAA USCRN | Station catalog; hourly air, humidity, rain, soil temperature and moisture at 5 / 10 / 20 / 50 / 100 cm; daily soil and air for calibration stations | Keyless files over HTTPS: one `hourly02` and one `daily01` file per station and year, and a station list | Hourly and daily; °C, mm, % RH, fractional moisture | Yes |
| USDA SCAN | Station catalog; the same hourly inputs where a station has the sensors | Keyless AWDB REST API | Hourly; units named per element | Yes |
| PRISM daily grid | Daily air maximum, minimum and precipitation at a point | Keyless RCC-ACIS `GridData`, grid 21 | Daily, about 4 km, through yesterday; °F and inches | Yes |
| NRCC interpolated grid | The same, as the fallback for days PRISM lacks | RCC-ACIS `GridData`, grid 1 | Daily, through today | Yes |
| Open-Meteo | The hourly analysis (air, humidity, rain for past hours); the default forecast; the point's elevation; place search for setup | Keyless JSON APIs | Hourly; 93 past days and 16 forecast days | Yes |
| Owner sensors: Home Assistant | The mapped entities' states, and the list of entities for setup | `GET {HA_URL}/api/states` with a bearer token | Instantaneous | No |
| Owner sensors: posted readings | Readings sent to TurfOps by any hub or script | `POST /api/v1/sensor-readings` with a bearer token | Instantaneous | No |
| National Weather Service | An alternative forecast | Keyless `api.weather.gov` | Hourly, about 6.5 days; rain amounts about 3 days | No |
| OpenWeatherMap | An alternative forecast | `GET /data/2.5/forecast` with an API key | 3-hourly, 5 days | No |

## What Every Client Does

### Units, sentinels and plausibility

| Quantity | Stored as | Dropped when |
|---|---|---|
| Air and soil temperature | °F | The source's missing marker (USCRN −9999, −99), or outside −80 to 150 °F |
| Relative humidity | Percent | Missing marker, or outside 0 to 100 |
| Precipitation | mm | Missing marker, negative, or more than 300 mm in an hour |
| Soil moisture | Fraction 0 to 1 | Missing marker, or outside 0 to 1 |

A dropped value is `None` in its row; the rest of the row stands. A value the source itself
flags as failed quality control is dropped the same way.

### Time

Every instant is UTC. An hourly row is stamped with the start of the hour it describes. A
source that stamps the end of the hour (USCRN) or reports in a station's local standard time
(SCAN) is converted by its client. A daily row keeps the source's own day; the record maps it to the lawn's days.

### Requests

- **Identification.** Every request carries a `User-Agent` naming TurfOps and its version. It
  carries no owner name, address or contact detail.
- **Timeouts.** 5 s to connect and 30 s per request, 120 s for a multi-year grid request.
- **One request at a time per host**, with at least 1 s between requests to the same host and
  2 s for RCC-ACIS, which publishes no limits.
- **Conditional fetches.** A file already held is re-requested with `If-Modified-Since`; "not
  modified" is a success that writes nothing.
- **Redirects stay on the origin asked.** A client follows a redirect only to the same scheme,
  host and port it asked, at most five in a row (the National Weather Service answers a point
  with a redirect to its canonical spelling). A redirect anywhere else is not followed and is
  an outage like any other non-success status; following it would let whoever answers choose
  where the server's next request goes.
- **Capped responses.** A response is read up to a cap and no further (`datasources/body.rs`):
  one whose declared length is over the cap is refused unread, and one with no declared length
  stops being read when it passes the cap. Either is an outage, with the size in the log. The
  cap is 64 MiB for the public sources and the place search (the largest real response, a station's yearly file or a
  multi-year grid span, is a few megabytes) and smaller for Home Assistant (below).
- **No retry inside a client.** A failure is returned; data sync owns when to try again.

### Cadence

Each client states how often its source has something new. Data sync schedules from this.

| Product | New data | Revisions to re-read |
|---|---|---|
| USCRN hourly, current year | Hourly | The last 3 days |
| USCRN hourly or daily, past years | Never; fetched once | None |
| USCRN daily for calibration stations, current year | Daily | The last 7 days |
| SCAN hourly | Hourly | The last 3 days |
| PRISM daily | Once a day | The last 7 days |
| NRCC daily | Once a day, only for days PRISM lacks | None |
| Hourly analysis | Hourly | The last 2 days |
| Forecast | Hourly | Replaced whole |
| Home Assistant entities | Every 5 minutes | None |
| Station catalogs | Monthly | Replaced whole |

### Errors

A transport failure, a non-success status, a body that does not parse, or a response missing
the span asked for is an outage of that source (`unavailable(Source::…, detail)`). The owner
sentence names the source and what depends on it; the detail (URL, status, body, parse error)
goes to the log only. A URL that carries a key is stripped from every error before it is
formatted, inside the client. A Home Assistant failure logs the path asked for and why
(transport, status, unreadable body, a response over its cap), never the address nor the
token. A USCRN file with lines that give no row logs the URL and how many
were skipped; the rows it could read are kept.

The Home Assistant and forecast clients expose a probe that makes their smallest real request,
so setup can test a connection the owner has just entered. Routine source status comes from
the outcome of scheduled fetches (data sync).

## The Clients

### USCRN

- **Catalog:** the network's station list (`stations.tsv`): WBAN number, state, location and
  name, latitude, longitude, elevation in feet, status, operation and network. The list also
  carries the reference network's regional networks (`USRCRN`, `Alabama-USRCRN`), which
  publish the same products from the same instruments, and stations abroad and closed. Rows
  of any of the three networks that are in the contiguous United States and operating are
  kept; the accuracy figures were scored on that set. The list does not say what a station measures. That is learned from the year so far of
  its own hourly rows on each current fetch and kept in the catalog; a later refresh of the
  list does not erase it.
- **Hourly (`hourly02`):** air temperature (the hour's average, with the hour's maximum and
  minimum), precipitation, relative humidity (dropped when its flag is not 0), and soil
  temperature and moisture at the five depths. The file's UTC time is the end of the observed
  hour, so each row is stamped one hour earlier.
- **Lag:** the network publishes hourly but can run two days behind; the yearly file and the
  network's hourly update feed end at the same hour.
- **Daily (`daily01`):** air maximum, minimum and mean, precipitation, and soil temperature at
  5 and 10 cm. Used for calibration stations only.
- **Span:** one station-year per request. A year the station did not operate is a 404, which
  is an empty success, not an outage.

### SCAN

- **Catalog:** the AWDB station list filtered to the SCAN network in the contiguous United
  States, with elevation in feet, the station's fixed UTC offset, its first date of record,
  and the elements each station reports with their depths and units. The API refuses a
  request for every element of every station, so the list is asked for narrowed to the
  hourly elements the record has inputs for.
- **Hourly:** air temperature, relative humidity, precipitation increment, and soil
  temperature and moisture at the sensor depths nearest 5, 10, 20, 50 and 100 cm (SCAN's
  standard depths are 2, 4, 8, 20 and 40 inches, which are those five). Units are read from
  the response and converted: temperatures arrive in °F, soil moisture and humidity in
  percent, precipitation in inches. Values are asked for with their quality flags
  (`returnFlags=true`): one flagged `S` (suspect) or as an NRCS estimate (`K`, `B`, `X`) is
  dropped; `V` (validated), `N` (no check applies) and `E` (edited for sensor noise) are kept.
- **Time:** a value's time is the station's fixed standard time, converted to UTC. An
  instantaneous reading (air, humidity, soil) is the reading at that time; a precipitation
  increment stamped *T* is the rain of the hour starting at *T*, so both are stored at *T*.
  Checked against the USCRN station 0.6 mi from Eros Data Center, SD, over April–October 2026:
  SCAN's rain at *T* matches USCRN's hour ending *T* + 1 h with r = 0.993 (0.27 at the next
  best alignment), and SCAN's air at *T* matches USCRN's reading at *T* to 0.7 °F.
- **Span:** up to one station-year per request.

### PRISM and NRCC (RCC-ACIS)

- One request returns a point's daily maximum, minimum and precipitation for any span, so a
  15-year backfill of one point is one request.
- Temperatures arrive in °F; precipitation in inches, converted to mm. The missing marker
  (−999) drops the value.
- Asked for it, the response reports the grid cell's own latitude and longitude; the client
  returns them so the record can show where the value is for. It does not report the cell's
  elevation.
- The two grids are one client with a grid parameter. NRCC is requested only for days PRISM
  returned nothing.

### Open-Meteo

- **Hourly analysis:** past hours' air temperature, relative humidity and precipitation at the
  point, from the forecast API's past days (up to 92) at first start and hourly thereafter.
  Soil variables are never requested: the reanalysis soil scored worse than the soil estimate.
  Only hours that have ended are returned. Temperature and humidity are the model's values at
  the start of the hour; Open-Meteo reports precipitation as the sum over the hour before its
  timestamp, so an hour's rain is the amount stamped at its end.
- **Point facts:** every response carries the model grid's elevation in metres, which the
  client returns in feet, the unit the station catalogs use.
- **Place search:** a name or postal code to at most ten candidate places in the United States
  with coordinates, for setup. The typed text is sent to Open-Meteo and nothing else is.
- **Forecast:** see "Forecast" below.
- **Terms:** free for non-commercial use, data under CC BY 4.0, a daily request allowance the
  schedule above stays far inside. Attribution is shown wherever its values are.

### Owner sensors

One kind of source, two ways in. Either way a sensor is a named thing mapped to exactly one
input: air temperature, humidity, rain, or soil temperature or moisture at one depth. The
mapping is made in the app and stored there.

- **Home Assistant.** The client lists entities with their units and device classes so setup
  can offer them, and reads the mapped ones on schedule. A reading is the entity's state, its
  unit of measurement, and the time it was last reported: `last_reported`, which moves each
  time the device reports even when the value is unchanged, or `last_updated` where a Home
  Assistant version does not provide it. A state that is not a number
  (`unavailable`, `unknown`) is no reading. A reading whose reported time is not later than
  the previous reading's is not stored again, so a clock set back or an entity restored from a
  backup cannot write over newer readings; one stamped more than 5 minutes in the future is
  refused, as a posted reading is, so a clock running ahead cannot keep a value looking
  current.
- **The Home Assistant address** is where the instance answers: `http` or `https`, a host, an
  optional port and an optional path prefix (an instance published under a path). It carries no
  user name or password, no query and no fragment; Home Assistant takes only the token. A
  trailing slash is dropped and a prefix with a `.` or `..` segment is refused, and two
  addresses are the same when they are equal after that. Its host may be on a private network
  or the server's own machine, which is where Home Assistant normally runs, but not a
  link-local address (169.254.0.0/16 or fe80::/10, IPv4-mapped included): no instance is
  reached at one, and it is the usual place for a cloud machine's own metadata. A host written
  as a link-local number is refused when the address is entered. A host name is resolved at
  connect time with its link-local results left out, and is refused only when none remain
  (`homeassistant.local` often resolves to both kinds). An address that does not fit makes no
  client, and so no request. The client asks only its three fixed API paths, appended to the
  address's path, never through a proxy from the environment. A response is capped at 64 KiB
  for the instance's description and for one entity's state, and at 16 MiB for the list of all
  entities (a large installation's list is a few megabytes).
- **What a refusal says.** An address that does not fit its shape, or names or resolves only
  to link-local addresses, is `Unusable::BadAddress`, which setup words for the owner. A
  redirect off the origin (an instance behind a proxy that sends `http` to `https`, typically)
  is its own outcome, worded "Home Assistant answered with a redirect to *origin*. Enter that
  address instead.", and is not followed. A response over its cap is the instance not
  answering.
- **Requests made for a page** (a connection test, the entity list, a sensor check, the entity
  check when a mapping is saved) run one at a time. One that has waited 10 s for its turn is
  an `OwnerSensors` outage (503) reading "Home Assistant is busy with another request. Try
  again in a moment.", so a burst of them cannot hold many capped responses in memory at once.
  The scheduled read does not wait behind them. With no sign-in, a caller who keeps tests
  running against a slow address can keep the owner waiting; that is part of what reaching the
  API allows.
- **Posted readings.** `POST /api/v1/sensor-readings` accepts one or more readings as
  `{"readings": [{"sensor": "Garden probe", "value": 61.2, "unit": "°F", "observed_at":
  "2026-11-24T15:00:00Z"}]}`; `observed_at` is optional and defaults to when the request
  arrived. The route exists only when `SENSOR_TOKEN` is set and requires it as a bearer token;
  without it, or with a wrong one, the answer is 401 and nothing is stored. A reading names its
  sensor by the name it was mapped under, matched without regard to case or surrounding space,
  and only sensors mapped for posted readings take them: a name that belongs to a Home Assistant
  sensor is refused, because two ways in would interleave one sensor's readings. Each sensor's
  readings in a request are taken oldest first, whatever order they were sent in, so a hub that
  buffered readings while offline builds a counter's rises correctly. A posted reading is then
  judged as a Home Assistant one is (units, plausibility, the 5-minute limit on future times, the
  rain rules, the previous reading), so the two ways in cannot drift apart. A reading not later
  than the sensor's previous reading is *unchanged*: not stored and not an error, so a sender
  resending a batch that was already accepted is told so rather than failed. Any other problem
  rejects that reading with a message naming the sensor and the problem, and the rest of the
  request is stored. Problems of one reading include a value that is not a number, a missing
  unit (an empty one is a unit, which only soil moisture as a fraction accepts), a name more
  than one mapped sensor has, and a time with no UTC offset, which would otherwise be guessed
  hours wrong. A body that is not a non-empty `readings` list fails the whole request. The
  answer lists what was stored, what was unchanged and what was rejected; it is 200 unless
  every reading was rejected, and 400 then. Readings are stored whether or not the lawn has a
  location yet, so a hub set up first loses nothing. Requests are taken one at a time: two at
  once for the same rain counter would each measure its rise from the same previous reading.
- **Status.** Each posted sensor's outcome is its source status, as for a Home Assistant
  sensor: an accepted or unchanged reading is a success, a rejected one a failure carrying the
  message. The first reading a sensor has accepted since the server started is logged at INFO;
  a rejection is logged at WARN once until that sensor next accepts one, so a misconfigured hub
  posting every minute does not flood the log.
- **Units** are converted from what the sensor declares: °C or °F; mm or inches; percent or
  fraction for soil moisture.
- **Rain** is mapped as one of two kinds. A *counter* reports a running total; the amount is
  the increase since the previous reading, and a decrease is a reset that counts as zero. An
  *amount* reports rain since its last reading and is used as is. A counter's first reading
  has nothing to rise from: it becomes the starting point and gives no amount. A rise of more
  than 300 mm in one reading is the precipitation ceiling below, so it is taken as a gauge that
  was replaced or reset to a higher total, counts as zero, and is logged.
- **The previous reading** of each sensor, its converted value and its reported time, is kept
  with the sensor's mapping, so the unchanged-time check and a counter's rise survive a
  restart and serve both ways in alike. Changing what a sensor is mapped to discards it: a
  value in one input's units says nothing about another's.
- **A reading that cannot be used** stores nothing: a state that is not a number, a unit the
  sensor's input does not accept (the owner can change an entity's unit in Home Assistant
  after mapping it), or a converted value outside its input's plausible range. For rain the
  range is per reading: an amount from 0 to 300 mm, and a counter's total no lower than zero,
  its rise being judged as above. Each is logged
  with the sensor and the problem, and the other sensors are still read.

### Forecast

`WeatherForecast` (`backend/src/models/forecast.rs`) is what every provider returns:

- `provider`: which provider it came from.
- `hourly: Vec<ForecastPoint>`: one point per provider slot, from the slot in progress, with the
  slot's length in hours, temperature, humidity, wind, precipitation in mm for the slot,
  probability of precipitation, gust, feels-like temperature, cloud cover and a condition.
  Every provider forecasts temperature, humidity and wind for its whole span, and a slot
  lacking one of them is not returned. Any other quantity the provider does not forecast for
  a slot is `None`, never zero: NWS rain amounts end about three days out.
- `daily_summary: Vec<DailyForecast>`: points grouped by lawn-local date through the app's
  `Clock`, each with high, low, mean humidity, total precipitation, maximum probability, the
  condition covering the most hours, mean wind, maximum gust and `hours_covered`, the sum of
  its slots' lengths. The total is `None` unless every slot of the day carries an amount: a
  sum over part of a day would read as a dry day.

| Provider | Slot | Horizon | Needs |
|---|---|---|---|
| Open-Meteo (default) | 1 h | 16 days | Nothing |
| National Weather Service | 1 h | About 6.5 days | Nothing |
| OpenWeatherMap | 3 h | 5 days | The key stored in the app |

How each provider's response becomes hourly points:

- **Open-Meteo** stamps temperature, humidity, feels-like temperature, wind, cloud cover and
  the WMO weather code at an instant, and precipitation, its probability and gust over the
  hour before the stamp. A point takes the first group from its start and the second from its
  end, so the last hour of the response, which has no end stamp, is not returned.
- **The National Weather Service** needs two requests: one to learn which forecast grid cell
  holds the point (kept for later fetches), and one for that cell's forecast. Each quantity
  is a list of values with the span each is valid for. A value stands for every hour of its
  span, except a precipitation amount, which is divided evenly across them. A slot's condition
  is its forecast weather when that is more than a chance; otherwise it follows sky cover.
- **OpenWeatherMap** gives 3-hour slots with rain and snow amounts, which are added.

The provider is chosen in the app. A provider chosen but not usable (no key) leaves the
forecast off with the reason shown; it does not fall back to another provider silently.

Day-level helpers, a contract consumed by rules, timing windows, the soil-temperature outlook
and landscape plants:

| Helper | Semantics |
|---|---|
| `DailyForecast::is_full_day` | `hours_covered >= 18` |
| `full_days()` | Only full days. Anything that needs a daily mean or judges a whole day must use this, because a forecast starts and ends mid-day |
| `next_hours(n)` | Points with `timestamp <= now + n h`. Points already past are not dropped, so the current slot counts |
| `next_days(today, n)` | Daily summaries with `date <= today + n`, partial days included. `today` is the caller's lawn-local date |
| `rain_expected_within(h, mm)` | `Some` when total precipitation in `next_hours(h)` ≥ `mm` or any slot's probability ≥ 0.5 |
| `max_temp_next_days(today, n)` | Highest daily high in `next_days(today, n)` |

## Settings Each Client Reads

| Setting | From |
|---|---|
| Home Assistant address and token | The app's stored connection (setup and sources) |
| OpenWeatherMap key | The app's stored key |
| Token for posted readings | `SENSOR_TOKEN`; the route is not mounted without it |
| Forecast provider, sensor mappings | The app's stored settings |
| The lawn's location | The lawn profile |

`HA_URL`, `HA_TOKEN` and `OWM_API_KEY` are read once, on a start that finds nothing stored for
them, and copied into the app's stored settings; after that they are ignored. A stored
credential is write-only: no response, log line or error ever carries it. The station and grid clients take
a station id or a point as an argument and read no setting at all.

## Failure and Degradation

| Failure | What the client returns |
|---|---|
| Host unreachable, timeout, 5xx | An outage of that source |
| 404 for a station-year file | Empty success |
| Body parses but has a hole inside the span asked for | An outage; nothing partial is returned. Missing days at the end of a grid span are not yet published, not a hole |
| A value is a sentinel, flagged or implausible | That value `None`, the row kept |
| Home Assistant entity not numeric, in a unit its input does not accept, or implausible | No reading for that sensor; the others are read |
| Home Assistant entity not found | No reading for that sensor; the others are read |
| Home Assistant unreachable | An outage of the owner's sensors (Home Assistant) |
| Forecast provider fails | A forecast outage; data sync keeps the previous forecast within its reuse limit |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|---|---|---|---|
| Where the Home Assistant address may point | Any host but a link-local one, checked again on what a name resolves to | Public addresses only; also refusing loopback; an allow-list in the environment | HLD decision: Home Assistant runs on the owner's network, often on the same machine. Link-local is never where an instance is and is the usual place for a cloud machine's metadata. Checking only the written address would let a name that resolves to a link-local one through. |
| Shape of the Home Assistant address | Scheme, host, port and path prefix; the client appends its own fixed paths | Any URL, used as a prefix | A query or fragment would swallow the path the client appends and make the whole request the caller's choice. Credentials in the address would be stored and shown outside the write-only rule for secrets. |
| Redirects | Followed within the origin asked, never off it | Never followed; followed anywhere | A source that redirects to its own canonical address is still that source. A redirect to another origin sends the next request, and for Home Assistant the token, wherever the answerer says. |
| Response size | A cap per kind of response, enforced while reading | Trusting the declared length; no cap | A source, or whatever answers at a Home Assistant address, can send a body of any size, and a parsed body takes several times its size in memory. The caps sit far above any real response. |
| Shape of a client | One per source, each returning rows in the record's units | One generic "provider" interface with per-source configuration | The sources share almost nothing: yearly fixed-width files, a REST API with per-element units, a grid POST. A common return type is the only abstraction that holds. |
| USCRN access | The per-station yearly files | The network's update feed of all stations per hour | A lawn needs one to six stations. The yearly file serves backfill and updates with one parser, is no staler than the feed, and a conditional request makes an unchanged file free. |
| Station history product | `hourly02` for basis stations, `daily01` for calibration stations | Hourly for all; daily for all | The record's coverage rule needs hours for a basis station. Calibration needs only daily soil, at a fortieth of the download. |
| Hourly analysis provider | Open-Meteo's forecast API past days | Open-Meteo's reanalysis archive; airport observations (IEM) | Against measured stations the forecast API's past hours counted humid hours within 2.9 h a day and agreed 84 % of the time, the archive 3.4 h and 80 %, a nearby airport 3.1 to 4.0 h. One keyless request serves any point. |
| Soil from Open-Meteo | Never requested | Use it where no station is near | Its rising 55 °F crossing scored 4 \| 21 days with a 4-day early bias against 2 \| 13 for the soil estimate. |
| Default forecast | Open-Meteo | National Weather Service; OpenWeatherMap | Keyless, hourly, 16 days, with humidity and rain amounts throughout. NWS is shorter and its rain amounts stop at about 3 days; OpenWeatherMap needs a key (HLD). |
| Forecast slot length | Carried on each point; `hours_covered` is the sum | Assume 3 h | Providers differ, and a day's coverage must mean the same thing for each. |
| A quantity a provider lacks | `None` | Zero | "No rain forecast" and "rain not forecast this far out" lead to different advice. |
| Provider not usable | Forecast off, reason shown | Fall back to the default provider | The owner chose a provider; answering from another without saying so breaks "every answer names its basis". |
| Posted request body | `{"readings": [...]}`, one shape for one reading or many | A bare reading or a bare array as well | One shape is one thing to document and show in setup; a list of one costs a sender nothing. |
| A posted reading not newer than the sensor's previous one | Unchanged: not stored, not an error | Rejected; stored over the earlier reading | A sender that resends an accepted batch after a lost response would otherwise be failed and retry forever; storing it would let an old reading rewrite a counter's starting point. |
| Matching a posted reading to its sensor | By name, case and surrounding space ignored, among sensors mapped for posted readings | By sensor id; by name among every sensor | A hub is configured by a person who reads the name in the app; an id is opaque. A Home Assistant sensor already has a way in. |
| Logging posted readings | INFO for a sensor's first accepted reading after a start; WARN for a rejection once until the sensor next accepts one | Every request; nothing | The owner needs to see a new hub working without a line a minute; a hub that keeps sending a bad unit says so once. |
| Posted readings | A bearer-guarded route, mounted only with `SENSOR_TOKEN` | Open to the local network; MQTT; a plug-in per hub | The product must not require Home Assistant (HLD tenet: the product stands alone), and an HTTP POST is what every hub and script can make. A write route with no guard would let anything on the network alter the lawn's record. |
| Home Assistant reading time | The entity's `last_reported`, else `last_updated` | The server clock at read time; `last_updated` alone | A stuck sensor otherwise looks current forever. `last_updated` moves only when the value changes, so a rain counter in a dry week or a steady soil probe would look dead. |
| Home Assistant units | Read from the entity | A unit setting per entity | The entity already declares it; a setting can only disagree with it. |
| Rain from a sensor | Declared as counter or amount at mapping | Guess from the readings | The two look alike until a reset or a dry week; a wrong guess doubles or zeroes the rain. |
| A sensor's previous reading | Kept with the sensor's mapping in the database | Kept in memory; read back from the stored readings | In memory, a restart loses a counter's starting point and with it the rain that fell while the app was down. The stored readings hold rain as amounts, not the counter's total, and are pruned after 7 days. |
| A counter's first reading | The starting point; no amount | Count it as zero | Zero says no rain fell in that hour, which nothing measured. |
| A counter rising more than 300 mm in one reading | Counts as zero, logged | Store it; cap it at 300 mm | No hour's rain reaches that ceiling, so the rise is a replaced or re-based gauge; storing it would write a flood into the record, and a cap would still invent rain. |
| Retries | None inside a client | Retry with back-off in each client | One place (data sync) knows the schedule and what else is due; a client that retries hides an outage and multiplies requests on a struggling host. |
| Identification | Application name and version only | Include a contact address, as some services request | The owner's details are private and are not sent to any service (HLD). |
| SCAN values AWDB estimated | Dropped, like a suspect value | Kept as station values; kept and marked | A station value stands as measured in every basis label; an agency's estimate is not a measurement. Dropping it lets the next source in the plan, or the labelled soil estimate, answer for the hour. |
| Key in errors | The URL is stripped inside the client | Rely on callers not to log it | OpenWeatherMap's key travels in the query string; the client is the only place that can guarantee it is never formatted. |
| Full-day cut-off | 18 of 24 hours | 24 hours; any coverage | Allows a small shortfall while excluding evening-only days. |

## Open Questions & Future Decisions

### Deferred

1. **RCC-ACIS publishes no terms or limits** and serves both grids. If it withdraws service,
   daily air and rain have no scored replacement: Open-Meteo's archive dated first fall
   freeze 8 | 30 days.
2. **The newest day's rain** comes from the hourly analysis, which caught 58 % of wet weeks in
   testing against PRISM's 88 %. It is replaced within a day or two.
3. **SCAN was not scored against USCRN.** Its sensors and siting differ; it is used only where
   no USCRN station is within the cut-off.
4. **Open-Meteo's free tier is for non-commercial use.** A hosted or commercial TurfOps would
   need its paid tier or another hourly analysis.
5. **Hobby soil-moisture probes report uncalibrated percentages.** The client converts units;
   it cannot tell a calibrated volumetric reading from a raw one, and the irrigation thresholds
   assume the former.
6. **Posted readings are not rate-limited.**
7. **A counter's rise across a gap lands in one hour.** After the app or Home Assistant has
   been down, the rain since the last reading is stamped at the first reading after the gap,
   so a day's total is right and its hours are not.

## References

- Parent: `docs/intent/weather-data/weather-data-design.md`.
- Siblings: `weather-record/` (what is stored and resolved), `soil-estimate/`,
  `environmental-views/` (connection status).
- `docs/intent/data-sync/`: the fetch schedule, retries, forecast reuse.
- `docs/intent/deployment/`: the environment settings and the outage vocabulary.
- [docs/plans: standalone-weather-sources](../../../plans/standalone-weather-sources.md): the
  source survey and every accuracy figure quoted here.
- NOAA USCRN `hourly02` and `daily01` product documentation; USDA NRCS AWDB REST API;
  RCC-ACIS web services; Open-Meteo API documentation; api.weather.gov; OpenWeatherMap
  5-day forecast.
