import re
import sys
import tomllib
from pathlib import Path

# takes the variables in variables.toml and sets all affected files to the values
# specified there. for example: Project version, API Spec version, ...
STATE_IS_DIRTY = False


def replace(file: str, pattern: str, replacement: str):
    global STATE_IS_DIRTY

    fpath = Path(file)
    text = fpath.read_text()
    if not re.search(pattern, text):
        STATE_IS_DIRTY = True
        print(f"Error: Pattern /{pattern}/ for file `{file}` did not match anything")
        sys.exit(2)
    new_text = re.sub(pattern, replacement, text)
    if text != new_text:
        fpath.write_text(new_text)
        print(f"Updated {file}")
        STATE_IS_DIRTY = True
    else:
        print(f"No changes needed in {file}")


with open("variables.toml", "rb") as f:
    file = tomllib.load(f)

version = file["version"]["backend"]
ec_version = file["version"]["elastic-companion"]
spec_version = file["version"]["openapi-spec"]
wp_dockerfile_version = file["version"]["test-dockerfile"]

rust_version = file["dependency-version"]["rustc"]
builder_image_digest = file["dependency-version"]["builder-image-digest"]
runtime_image_digest = file["dependency-version"]["runtime-image-digest"]
for name, digest in [
    ("builder-image-digest", builder_image_digest),
    ("runtime-image-digest", runtime_image_digest),
]:
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        print(f"Error: {name} `{digest}` in variables.toml is not a sha256 digest")
        sys.exit(2)

trackfile = file["resources"]["trackfile"]
swagger_ui_download_url = file["resources"]["cached-swagger-ui"]
swagger_ui_cksum = file["resources"]["cached-swagger-ui-checksum"]

database_state_url = file["resources"]["testing-database-state"]
database_state_url_cksum = file["resources"]["testing-database-state-checksum"]

rel_artifacts = " ".join(sorted(file["artifacts"]["bin-deploy"]))

# spec version
replace(
    "pazufa-backend-lib/src/utils/status.rs",
    r'pub const SPEC_VERSION: &str = "\d+\.\d+\.\d+";',
    f'pub const SPEC_VERSION: &str = "{spec_version}";',
)
replace(
    "pazufa-models/Cargo.toml",
    'version\\s*=\\s*"\\d+\\.\\d+\\.\\d+"\n',
    f'version = "{spec_version}"\n',
)

# backend version
replace(
    "docker-compose.yml",
    r"    image: pazufa/backend:\d+\.\d+\.\d+",
    f"    image: pazufa/backend:{version}",
)
replace(
    "docker/Dockerfile",
    '# backend-label[\n\r \v\t\f]+LABEL org.opencontainers.image.version="\\d+\\.\\d+\\.\\d+"',
    f'# backend-label\nLABEL org.opencontainers.image.version="{version}"',
)
replace(
    "pazufa-backend/Cargo.toml",
    'version\\s*=\\s*"\\d+\\.\\d+\\.\\d+"\n',
    f'version = "{version}"\n',
)
replace(
    "pazufa-backend-lib/Cargo.toml",
    'version\\s*=\\s*"\\d+\\.\\d+\\.\\d+"\n',
    f'version = "{version}"\n',
)
replace(
    ".woodpecker/deploy.yml",
    r"  - &version \"\d+\.\d+\.\d+\"",
    f'  - &version "{version}"',
)
replace(
    "./scripts/copybash.sh",
    r"IMAGE=\"pazufa/release-binaries:.*\"",
    f'IMAGE="pazufa/release-binaries:{version}"',
)

# ec version
replace(
    "elastic-companion/Cargo.toml",
    'version\\s*=\\s*"\\d+\\.\\d+\\.\\d+"\n',
    f'version = "{ec_version}"\n',
)
replace(
    "docker-compose.yml",
    r"    image: pazufa/elastic-companion:\d+\.\d+\.\d+",
    f"    image: pazufa/elastic-companion:{ec_version}",
)
replace(
    "docker/Dockerfile",
    '# ec-label[\n\r \v\t\f]+LABEL org.opencontainers.image.version="\\d+\\.\\d+\\.\\d+"',
    f'# ec-label\nLABEL org.opencontainers.image.version="{ec_version}"',
)
replace(
    ".woodpecker/deploy.yml",
    r"  - &companion_version \"\d+\.\d+\.\d+\"",
    f'  - &companion_version "{ec_version}"',
)

# track file
replace(
    "docker/Dockerfile",
    r"ARG TRACK_PATH=\"https://.*\"",
    f'ARG TRACK_PATH="{trackfile}"',
)
replace(
    ".woodpecker/testing.yml",
    r"  - &trackpath \"https://.*",
    f'  - &trackpath "{trackfile}"',
)
replace(
    "README.md",
    r"curl -o target/tracks.toml.*",
    f"curl -o target/tracks.toml {trackfile}"
)


# swagger_ui download url / checksum
replace(
    ".woodpecker/testing.yml",
    r"  - &swagger_ui_download_url \"https://.*",
    f'  - &swagger_ui_download_url "{swagger_ui_download_url}"',
)
replace(
    ".woodpecker/staging.yml",
    r"  - &swagger_ui_download_url \"https://.*",
    f'  - &swagger_ui_download_url "{swagger_ui_download_url}"',
)
replace(
    ".woodpecker/deploy.yml",
    r"  - &swagger_ui_download_url \"https://.*",
    f'  - &swagger_ui_download_url "{swagger_ui_download_url}"',
)

replace(
    "docker/Dockerfile",
    r"ARG SWAGGER_UI_CKSUM=\".*\"",
    f'ARG SWAGGER_UI_CKSUM="{swagger_ui_cksum}"',
)

# legacy db state
replace(
    "docker/woodpecker.Dockerfile",
    r"ARG DATABASE_STATE_URL=\"https://.*\"",
    f'ARG DATABASE_STATE_URL="{database_state_url}"',
)
replace(
    "docker/woodpecker.Dockerfile",
    r"ARG DATABASE_STATE_URL_CKSUM=\".*\"",
    f'ARG DATABASE_STATE_URL_CKSUM="{database_state_url_cksum}"',
)


# woodpecker rust image version
replace(
    "docker/woodpecker.Dockerfile",
    r"LABEL version=\".*\"",
    f'LABEL version="{wp_dockerfile_version}"',
)
replace(
    ".woodpecker/testing.yml",
    r"  - &rust_image pazufa/rust-woodpecker:.*",
    f"  - &rust_image pazufa/rust-woodpecker:{wp_dockerfile_version}",
)
replace(
    ".woodpecker/deploy-rust-woodpecker.yml",
    r"  - &version \".*\"",
    f'  - &version "{wp_dockerfile_version}"',
)
replace(
    ".woodpecker/speccheck.yml",
    r"  - &rust_image pazufa/rust-woodpecker.*",
    f"  - &rust_image pazufa/rust-woodpecker:{wp_dockerfile_version}",
)
replace(
    ".woodpecker/audit.yml",
    r"  - &rust_image pazufa/rust-woodpecker.*",
    f"  - &rust_image pazufa/rust-woodpecker:{wp_dockerfile_version}",
)

# rust toolchain version used in docker builds
replace(
    "docker/woodpecker.Dockerfile",
    r"FROM rust:.*-bookworm AS base",
    f"FROM rust:{rust_version}-bookworm AS base",
)

# base images used in docker/Dockerfile, pinned by digest
replace(
    "docker/Dockerfile",
    r"FROM --platform=\$BUILDPLATFORM rust:\S+ AS base",
    f"FROM --platform=$BUILDPLATFORM rust:{rust_version}-slim-bookworm@{builder_image_digest} AS base",
)
replace(
    "docker/Dockerfile",
    r"FROM gcr.io/distroless/cc-debian12:nonroot@\S+ AS (pazufa-backend-runner|elastic-companion-runner)",
    f"FROM gcr.io/distroless/cc-debian12:nonroot@{runtime_image_digest} AS \\1",
)

# deployment artifacts

replace(
    "docker/Dockerfile",
    r'ARG RELEASE_ARTIFACTS=".*"',
    f'ARG RELEASE_ARTIFACTS="{rel_artifacts}"',
)

if STATE_IS_DIRTY:
    sys.exit(1)
