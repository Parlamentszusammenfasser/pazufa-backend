# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.3.7 / Spec 0.2.10] - 2026-12-16
### Added
- There is an `order` parameter on the GET endpoints for vorgang and
  sitzung, but not calendar endpoints. The parameter can take the values
  asc and desc, and reverses the current ordering with each. (#257)
- There is now a configuration option to add the URL by which the
  Backend is reachable from the outside, even through a reverse proxy.
  This is necessary as a prerequisite for adding RSS/Atom feeds (#256)
- There is a new script to help managing authentication with the backend
  including: key creation, deletion, listing, status and rotation. The
  Script is in ./scripts/auth_tool.py, and is interactive
- There are two now config options for the database connection pool:
  `DATABASE_CONNECTIONS_MIN` and `..._MAX` to configure the amount of
  parallel connections the backend can have with the database. (#267)
- The Elastic Companion can now be configured which index names it
  should use for syncing objects. The env variables for that are called:
  `PAZUFA_ELASTIC_COMPANION_INDEX_VORGANG`, `..._sitzung` and
  `...dokument`. (#260)
- the Elastic Companion supports deletion of objects, which are passed
  through to ES. NOTE that for that to happen a tombstone table has been
  introduced, which records deletions. If that table blows up in size,
  you might want to prune the table with tombstones older than X (#277)
  Thanks to quannten24 for your work.
### Changed
- The order in which auth keys are returned is now in order of expiry, 
  with first expiry coming first
- The Dockerfile was switched from using emulation to cross-compilation
  for building the arm64 image. That cuts down build times by roughly three
  quarters. (#266)
- Database Constraint Violations will now be reported as 409 CONFLICT
  (#269)
- The elastic Companion now uses the `elasticsearch` crate instead of
  the custom reqwest client (#278)
- the docker CI and builder image now use rustc 1.100.1
### Security
- The Dockerfile now uses hash-pinned images with reduced dependencies
  for the runtime container. (#266)
### Removed
- Mail Support was removed from the backend. The Configuration options
  and environment variables required to do it were removed as well.
  The backend cannot in any way reach out into the world.
- bw-einsatz is now set to fail when deserializing a Vorgang
- in the Dockerfile, the Healthcheck was removed (#266)
### Fixes
- The README and CONTRIBUTING md files gave deprecated information about
  how to set up and develop with this backend. This has been updated
  (#246)
- There was a bug where Vorgang-Level schlagworte were not merged
  correctly. That has been fixed (#253)
- The Ratelimiting interval config env variables `REQUEST_LIMIT_INTERVAL`
  was change to use milliseconds. The rate limit remains global to add a
  layer of DOS protection. The ratelimit works by emptying a bucket of
  `REQUEST_LIMIT_COUNT` tokens with each request, and every
  `REQUEST_LIMIT_INTERVAL` ms adding a single new token to this bucket (#262)
### Performance
- The PUT / Merge performance should improve noticeably. A few
  unnecessary clones were factored out (#263)
- the build profile `profile-release` was introduced in the Workspace
  Cargo.toml and can be used for profiling operations
### Impact On
#### Scraper Maintainers
- higher backend performance when pushing objects, meaning less
  disconnects for large ones
- bw-einsatz is now unavailable as Vorgangstyp. If you still use it,
  discontinue and replace it with bu-antrag-bweinsatz
- Database Constraint violations are now returned as 409 CONFLICT
  instead of the internal error. However that is still logged. (#269)
#### API Consumers
- you can now switch the order in which results are returned with the
  order={desc|asc} parameter
#### Hosting / Deployment
- The Elastic Companion can now be configured which index names it
  should use for syncing objects. The env variables for that are called:
  `PAZUFA_ELASTIC_COMPANION_INDEX_VORGANG`, `..._sitzung` and
  `...dokument`. (#260)
- The Elastic Companion accesses the tombstone tables. Those record
  which objects have been deleted. Each tombstone record is 28 bytes
  wide, so occasionally it might be advisable to clear tombstones older
  than X amount of time. Currently only the EC uses them, but in the
  future other companion applications might do that too.
- New or Updated Configuration Options in the Backend:
    - `REQUEST_LIMIT_INTERVAL` are now milliseconds instead of seconds
    - `PUBLIC_URL` is to be filled with the public base URL via which the 
      backend is reachable (i.e. the `/` path)
    - `PAZUFA_TOMBSTONE_WARN_LIMIT` is the size after which for every
      new delete a warning is printed that hints at how to clean up the
      tombstone tables. Does not have to be configured manually.
    - `DATABASE_CONNECTIONS_MIN`, `..._MAX` configure the connection
      pool size of the backend
- the Script under ./scripts/auth_tool.py is a helpful tool to create
  update and delete keys. It is an interactive thing leading you through
  the process.
- The docker healthcheck has been removed from the runner image. You
  need to implement your own if you want to have an indication of
  container state.

## [0.3.6 / Spec 0.2.9] - 2026-11-12
### Added
- Some Enumeration Variants:
    - Doktyp: Berichtigung
    - Vorgangstyp: Staatsvertrag and Nachtragshaushalt
- Endpoints for Vorgang bulk GET and vorgang bulk deletion now have
  filters for Sachgebiet and Ressort calls `sg` and `rt` respectively
### Changed
#### Internal Changes
- The data models now have their own Crate, pazufa-models. The
  conceptual idea of that is: pazufa-models contains everything needed
  to validate, build and read from data models, and the backend-lib is
  there to provide support for API and Database Operations
- Following that change, The tests now rely on the Arbitrary Trait to
  generate random models, which makes them fit for future fuzzing tests
- The Track-Validation crate now relies on less dependencies, and has a
  more general interface for conflict detection.
- Building on that change, the actual code for the validation of a
  Vorgang was moved from the database module of backend-lib to
  pazufa-models

### Deprecated
- the Variant `bw-einsatz` is now considered Deprecated. The next
  release will remove it. Use `bu-antrag-bweinsatz` instead.
### Fixed
- Haushaltsgesetze did not have a vg_class entry in the database. The
  class-mechanism that underlies this is very similar to
  parliament-classes, and was thus migrated to also be maintained in
  rust code, and removed from the database. The track now has its class, 
  and bugs like #227 this should be easier to prevent in the future.

### Security
### Removed
### Impact on Scraper Maintainers
- The backend now enforces the No-Past-Stations-Rule: No station can
  have a zp_start less than now
- Error messages might be more clear in certain cases
- prefixmatch shows a more localized error on where the inputs are
  conflicting with the track
### Impact on API Consumers
### Impact on Hosting / Deployment
- the changes should result in minor build time reductions
- This contains changes to input validation, please give it a longer
  testing period on staging and see what breaks

## [0.3.5 / Spec 0.2.8] - 2026-10-23
### Added
- The deployed docker image now contains a copy of what the backend
  generates as openapi.yml
- There is a new Docker image in the pazufa/ repo, called
  pazufa/release-artifacts, which is versioned together with the
  backend. This is a `scratch` image containing 
  - arm64/amd64 binaries that are to be released
  - tracks.toml
  - openapi.yml
### Fixed
- The Version of the Spec is now checked in CI: If a branch starts with
  spec/*, it is considered for the spec workflow checking for new > old
- the spec is now deployed after build to a new branch in
  PaZuFa/parlamentszusammenfasser, and a PR is opened.
- dependency crates failing an audit were updated
### Changed
#### Internal Changes
- The set-version script now also checks if its Regexes match anything,
  and fails otherwise
### Impact on Hosting / Deployment
- this is practically the exact same version, just with a lot of new CI
  checks and the correct API version
### Impact on Scraper Maintainers
### Impact on API Consumers
- the version of the spec is now displayed correctly
## [0.3.4 / Spec 0.2.8] - 2026-10-14
### Added
- `if-modified-since` now also accepts RFC2822 Datetimes (#202)
- Doktyp has additional Variants (thanks @se-jaeger!) (#195)
  - beschlussprotokoll
  - inhaltsprotokoll
- Stationstyp has additional variants (#203)
  - `parl-anhoerung`
- Vorgangstyp has additional variants (#203)
  - `gg-land-haushalt-parl`
- Vorgang now features a vorgang-level summary-tuple vector
  (PazuFa/parlamentszusammenfasser#55)
- There is a naive Etag implementation that saves a bit of bandwidth (#113)
  This means there will be: 
  - strong `etag` headers on each object sent
  - a correct handling of `if-none-match`
  However, the implementation is not very efficient and still does a
  whole fetch / database thingy, only the bandwidth is saved.
- there is now a tiebreaker in place in the `Station` object that works
  by being a secondary order criterion after zp_start (#57)
- there is now a command line tool to trackvalidate vorgang objects
  given a tracks.toml. This simplifies checking if a debug dump is an
  actually sensible vorgang
### Changed
#### Internal Changes
- A few functions from pazufa-backend-lib/src/api/* were moved to the
  binary (pazufa-backend). These were mostly just thin wrappers around a
  single DB Query or similar. These are their opcodes:
  - `auth_status`
  - `auth_post`
  - `auth_delete`
  - `auth_metadata`
  - `keytag_listing`
  - `dokument_delete_by_id`
  - `sitzung_delete`
  - `kal_get`
  - `kal_date_get`
  - `s_get`
- renamed  LTZF* to Pazufa* (Server|Error)
- CreateAPIKey has been refactored
- Woodpecker rust docker testing image updated to rust 1.99; rust
  version used for building there and in the final dockerfile was added
  to `variables.toml`
- The insert module has been refactored
- Refactored validation logic, s.t. parliament classes (BR/BT being
  handled as one for example) are now defined in the binary 
#### External Changes
- Stations without any documents are now also matchable to stations in
  the database without documents. This should be watched.
### Deprecated
### Removed
- the `parl_class` table has been removed from the database (#209)
### Fixed
- Versioning Script had a false line regex to update the spec version (#194)
- Unicode characters producing `\0` in effect could crash transactions.
  These are now rejected. (#201)
- Regex Parsing could crash on parsing choiceboxes (thanks @nobkd!)
  (#208)
- The whole regex matching logic has been rewritten to use modified Glushkov-NFAs (#209)
  There is one breaking change for the track-validation crate which lead
  to a version bump: A regex which has leftover input after the regex
  has been consumed is now returning `false` instead of `true`; 
  This Fixes #207
- VGTypes other than `vgtyp` were silently dropped. This was due to the
  types not being inserted prior to inserting the tuples (#211)
### Security
### Impact on Scraper Maintainers
- Please use the freshly introduced `gg-parl-haushalt` for any 
  Haushaltsgesetzgebung in your BL
  For context see
  <https://codeberg.org/PaZuFa/pazufa-backend/issues/150>
- Please merge all Vorgänge that are descending from one
  Initiativdrucksache into a single vorgang, even Haushaltseinzelpläne
- Please merge Ausschusssitzungen together if they 
  - have the same gremium
  - happen in between the same reading
  - for more context and an example see <https://codeberg.org/PaZuFa/parlamentszusammenfasser/issues/53#issuecomment-23218126>
- Please DO NOT USE artificial `zp_start` values for ordering stations,
  instead use `meta_tiebreaker` to break ties
### Impact on API Consumers
- Please do note that the `etag` and `if-none-match` headers are now
  available to use
### Impact on Hosting / Deployment
- Please do note that the `etag` and `if-none-match` headers are now
  available to use for caching if available

## [0.3.3 / Spec 0.2.7] - 2026-09-12
### Added
- A Bulk delete Endpoint that is meant for deleting many `Vorgang` 
  objects at once by Filters. `DELETE /api/v2/vorgang` follows the same 
  semantics as `GET /api/v2/vorgang` with the exception of empty filters, 
  in which case calling this Endpoint is a No-Op (#190, Spec v0.2.7)
- `vorgang.schlagworte[]` was added and is meant to replace 
  `vorgang.stationen[].schlagworte[]`. Prefer this over the old ways.
  (#185, Spec v0.2.7)
- Nameable `Keytags`: `Keytags` can now be named by providing a field named
  `keytag_prefix` when calling `POST /api/v2/auth`. This field is
  limited to 10 Characters at a maximum and optional. The remaining 6
  characters will be filled with random alphanumeric characters.
- The Version of the spec is now also part of the struct returned by
  `/api/v2/status` (#184)

### Changed
#### Internal Changes
- Fixing #188 now means delete and a few others accept generic
  `PgExecutor` Objects
- `parl-verfgstopp` -> `postparl-vgstp` (#185, Spec v0.2.7)
- in CI an additional step now takes an old database dump, replays it
  and applies the new migrations to it. This is meant to catch a few
  nasty bugs we had in the past.

#### External Changes
- gg-einspruch and gg-zustimmung are replaced by 13 types specified
  here: (PaZuFa/parlamentszusammenfasser#62), a few of which are
  equivalent in three classes: those initiated by breg, those init'd by
  others and `bu-antrag-bweinsatz`

### Deprecated
- mirroring the addition above, `vorgang.stationen[].schlagworte[]` is
  being deprecated. It remains on the wire until a breaking change, when
  it will be removed together with `trojanergefahr`.
  All Schlagworte submitted in this field will henceforth be merged
  directly into `vorgang.schlagworte[]` by the backend.
### Removed
### Fixed
- The database is now no longer bootlooping when the backend database
  user is not SUPERUSER. The only requirement is `CREATEROLE`, with
  which a user named `pazufa_ro` is created, with the password supplied
  to the backend via environment variable, as before.
  Example: `ALTER USER pazufa_database_user CREATEROLE;`
- The Dockerfile now has a default value for `PAZUFA_PORT` baked
  in (8080). That should fix #173 (#175)
### Security
- New Passwords are now issued with Argon2id-Hashes; Existing passwords
  remain valid, but when all are expired that use sha256 this will be
  removed (#172)

### Impact on Scraper Maintainers
- Use `vorgang.schlagworte[]` instead of
  `vorgang.stationen[].schlagworte[]` to record keywords that have
  meaning for the whole vorgang. Otherwise use the keyword vector in
  `dokument`
- if you are trying to convey that a law was revoked by a constitutional court,
  the station type you are looking for is `postparl-vgstp`
- If you are maintaining the BT-Scraper, you should know about the
  `Vorgangstyp` entries that just arrived for you

### Impact on API Consumers
### Impact on Hosting / Deployment
- when provisioning keys, please tag them with something that can
  be recognized later, e.g.: BBKey, BYAdmin, MASTER, ...
- The bulk delete endpoint is for you, if you want to wipe staging.
  Example: `DELETE /api/v2/vorgang?p=BY` deletes all of Bayern.
