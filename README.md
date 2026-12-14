# Pazufa-Backend
# Abstract
This is the backend of the PaZuFa Project. It is responsible for merging
and sanity-checking the data the scrapers send in. It also provides a
public API to read the dataset of parliamentary proceedings.

Feel free to open Issues or PRs, we are actively looking for contributers!

# Setup Instructions
## Backend Development Prerequisites
### Setting up Rust
Set up rustc, cargo etc as described [on the rustup page](https://rustup.rs/).
### Setting Up Tooling for Rust
To run CI checks locally, you need: 
- cargo-audit (`cargo-audit`)
  runs auditing checks for known vulnerabilities in dependency crates
- cargo-sort (`cargo sort -wg --order workspace,package,profile,features,lib,bin,dependencies,dev-dependencies,lints`)
  runs a formatting pass on all the Cargo.toml files in the workspace to
  ensure formatting is consistent
- cargo-machete (`cargo-machete`)
  runs a check of unused dependencies that are listed in the Cargo.toml

and the sqlx tooling described below.
Install via: `cargo install cargo-audit cargo-sort`

### Database Setup
The project currently only works with postgres. Thus, set up a postgres 
database and specify the environment variables as seen in the .env file, 
with changes as pertaining to your specific database setup.

The shortcut is to run the database service from docker compose:  
`docker compose up -d pazufa-database`

### Setting up SQLX
#### Installing
Sqlx is the tool and framework we use to set up, manage and connect to 
the database. Because sqlx is not only a crate, but also a command line 
tool to run database setup, migration and all those things, you need to 
install the tool separately.

To set up sqlx, run:  
`cargo install sqlx_cli --no-default-features --features postgres`. 

If there is an error like 
```
note: ld: library not found for -lpq
clang: error: linker command failed with exit code 1 (use -v to see invocation)
```
Install the Postgres C libraries and rerun the command. 
On Debian based systems this could for example be: `sudo apt install libpq-dev`.
More information on this process can be found [here](https://sqlx.dev/article/How_to_install_SQLX.html).

#### Usage 
SQLX does compile-time query checking. This means you will need a
configured database state that already contains all the tables and 
structure _before the program is run for the first time_.
You need a DATABASE_URL that points to the database previously set up 
with docker-compose. Currently that would be:

`export DATABASE_URL=postgres://pazufa-user:pazufa-pass@localhost:5432/pazufa` (bash)  
`set -x DATABASE_URL postgres://pazufa-user:pazufa-pass@localhost:5432/pazufa` (fish)  

To set up the database for development you will need to run:  
`sqlx database setup`

To reset the database to the empty-but-configured state, run:  
`sqlx database reset -f`

## Building and running the project
1. make sure your cwd is this directory
2. fetch the track file you want to use with this server. For example: 
  ```bash
  mkdir target || true
  curl -o target/tracks.toml https://codeberg.org/PaZuFa/parlamentszusammenfasser/raw/tag/v0.2.9+v0.1.4/tracks.toml
  for d in ./*; do
      if [ -f "${d}/Cargo.toml" ] && [ ! -e "${d}/tracks.toml" ]; then 
          ln -s ../target/tracks.toml "${d}/tracks.toml"
      fi
  done 
  ```
3. run `cargo build` to build the project
4. `cargo run --bin pazufa-backend` to run it.  Easy!

You can configure the backend either via command line arguments or via 
environment variables. This  project uses the `dotenvy` crate, so 
configuring via .env files is very much the way to go if you have a 
complex configuration and want to run this in your directory.

## One-Step Setup For Scraper Development
To just "get it up and running", i.e. locally as a counterpart during 
scraper development, please run:
`docker compose up -d pazufa-backend` (every time you want the service to start)

`-d` is for detach, logs are then visible via 
`docker logs -f <container>`, it can be stopped via 
`docker stop <container>`, the `<container>` you can get via `docker ps`.

It will be available on http://localhost:8080 and the api key you
need is `pazufa-ABRAKADABRAHEXEN-DRACHENSCHUPPENHAARFAERBEMITTELVERORDNUNGSBLATTFASERSTRUKTURWASSERMINDESTAUFNAHMESTEMPELGESETZ1A6a3671b9`. 
To set the key, use: 
- `export PAZUFA_KEYADDER_KEY=pazufa-ABRAKADABRAHEXEN-DRACHENSCHUPPENHAARFAERBEMITTELVERORDNUNGSBLATTFASERSTRUKTURWASSERMINDESTAUFNAHMESTEMPELGESETZ1A6a3671b9` (bash)
- `set -x PAZUFA_KEYADDER_KEY pazufa-ABRAKADABRAHEXEN-DRACHENSCHUPPENHAARFAERBEMITTELVERORDNUNGSBLATTFASERSTRUKTURWASSERMINDESTAUFNAHMESTEMPELGESETZ1A6a3671b9` (fish)

Note that this key has full permissions within the backend and can push 
past some sanity checks on certain endpoints.
If you want to specifically test with a limited scope to catch bugs in 
your implementation, proceed as follows:

- run `curl https://localhost:8080/api/v2/auth -X POST -d '{"scope": "collector"}' -H "Content-Type: application/json" -H "x-api-key: pazufa-ABRAKADABRAHEXEN-DRACHENSCHUPPENHAARFAERBEMITTELVERORDNUNGSBLATTFASERSTRUKTURWASSERMINDESTAUFNAHMESTEMPELGESETZ1A6a3671b9"`
- take the key your client and plug it into the `x-api-key` http header
  of your scraper's requests

Please also note that this requires port 8080 not to be occupied by any other
program. If you wish to utilize a different port you must set it in the
`docker-compose.yml` itself by changing this line:
`- 8080:8080` to `-<your port>:8080`.

Instead of using the pre-built image from the DockerHub, 
Note that on newer docker versions this might fail due to some weird
permission issues.
The manual build command to build `pazufa/backend:testing` is: 
`docker buildx build . --network=host --target pazufa-backend-runner -t pazufa/backend:testing -f docker/Dockerfile`
replace `:testing` with `:version` if you want to use it in the
docker-compose file.
