{
  description = "Pazufa Development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      flake-utils,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        overlays = [ (import rust-overlay) ];
        pkgs = import nixpkgs {
          inherit system overlays;
        };

        # Use stable Rust with rust-src (needed for rust-analyzer)
        # Swap this line for `pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml`
        # if you use a rust-toolchain.toml file.
        rustToolchain = pkgs.rust-bin.stable.latest.default.override {
          extensions = [
            "rust-src"
            "rust-analyzer"
          ];
        };
      in
      {
        devShells.default = pkgs.mkShell {
          nativeBuildInputs = with pkgs; [
            rustToolchain
            pkg-config
            sqlx-cli
            cargo-audit
            cargo-sort
            python314
            python314Packages.rich
          ];

          buildInputs = [
            pkgs.openssl
            pkgs.postgresql
          ];

          # Ensures rust-analyzer and IDEs can find the Rust standard library source
          RUST_SRC_PATH = "${rustToolchain}/lib/rustlib/src/rust/library";
          DATABASE_URL = "postgres://pazufa_pg:pazufa_pg@localhost:5432/pazufa";
          PAZUFA_KEYADDER_KEY = "pazufa-ABRAKADABRAHEXEN-DRACHENSCHUPPENHAARFAERBEMITTELVERORDNUNGSBLATTFASERSTRUKTURWASSERMINDESTAUFNAHMESTEMPELGESETZ1A6a3671b9";
          PAZUFA_PORT = "8080";
          PAZUFA_METRICS_OTEL_EXPORTER_OTLP_ENDPOINT = "http://localhost:9090/api/v1/otlp/v1/metrics";
          PAZUFA_LOGS_OTEL_EXPORTER_OTLP_ENDPOINT = "http://localhost:3100/otlp/v1/logs";
          PAZUFA_TRACES_OTEL_EXPORTER_OTLP_ENDPOINT = "http://localhost:4318/v1/traces";
          PAZUFA_RO_DBPASS = "pazufa-ro-pass";
          RUST_LOG = "warn,pazufa_backend=info";

          # elastic
          ELASTICSEARCH_USER = "elastic";
          ELASTICSEARCH_PASS = "elastic-testpassword";

        };
      }
    );
}
