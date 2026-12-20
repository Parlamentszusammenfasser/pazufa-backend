FROM rust:1.100.1-bookworm AS base 

LABEL maintainer="Benedikt Schäfer"
LABEL description="Image for CI with Rust with some prebuilt toolings"
LABEL version="1.5.0"

ENV OPENAPI_GENERATOR_VERSION=7.20.0
ARG OPENAPI_GENERATOR_VERSION=7.20.0
ARG DATABASE_STATE_URL="https://drive.usercontent.google.com/download?id=17lXDQ3A9jHdQbwxm73A0RP-t62SB7gpk&export=download&confirm=t&uuid=ae4de399-6414-4978-80bf-1d2dc144cd4c"
ARG DATABASE_STATE_URL_CKSUM="afb865b27063d29877e9bf19a705d63b5dfe83a085f9e2f1d562ad3b4d82c0ea"

RUN rustup component add clippy rustfmt
RUN cargo install sqlx-cli  --no-default-features --features postgres,native-tls --locked
RUN cargo install cargo-audit  --locked cargo-machete cargo-sort

RUN apt update && apt install maven jq p7zip-full postgresql-client yq python3-requests -y --no-install-recommends && apt clean
ADD --chmod=0500 https://raw.githubusercontent.com/OpenAPITools/openapi-generator/master/bin/utils/openapi-generator-cli.sh /oapigen/openapi-generator-cli
RUN /oapigen/openapi-generator-cli version

ADD --chmod=0444 --checksum="sha256:${DATABASE_STATE_URL_CKSUM}" ${DATABASE_STATE_URL} /pazufa/dbstate.sql.7z
