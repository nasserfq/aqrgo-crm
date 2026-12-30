# syntax=docker/dockerfile:1.7
# Built by GitHub Actions; the server only pulls the finished image.

FROM rust:1-bookworm AS build
WORKDIR /src
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake clang \
 && apt-get clean
# sccache (pinned, checksum-checked) caches compiled crates between CI runs.
ARG SCCACHE_VERSION=0.21.0
ARG SCCACHE_SHA256_AMD64=178e37c0b0d48f8f95f72b6ea9e1f2c1327be93822dc98de36d25c851dc65c80
ARG SCCACHE_SHA256_ARM64=3665b29aa28a6bf40eb13cbc559a0597822d3cf6c868015de1dacd8372266918
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
      amd64) target=x86_64-unknown-linux-musl; sum="$SCCACHE_SHA256_AMD64" ;; \
      arm64) target=aarch64-unknown-linux-musl; sum="$SCCACHE_SHA256_ARM64" ;; \
      *) echo "no sccache build for this platform" >&2; exit 1 ;; \
    esac; \
    name="sccache-v${SCCACHE_VERSION}-${target}"; \
    curl -fsSL -o /tmp/sccache.tgz "https://github.com/mozilla/sccache/releases/download/v${SCCACHE_VERSION}/${name}.tar.gz"; \
    echo "${sum}  /tmp/sccache.tgz" | sha256sum -c -; \
    tar -xzf /tmp/sccache.tgz -C /usr/local/bin --strip-components=1 "${name}/sccache"; \
    rm /tmp/sccache.tgz
COPY . .
# In GitHub Actions the workflow passes the Actions cache credentials as build
# secrets (never stored in a layer), and sccache keeps compiled crates in the
# GitHub Actions cache. A local `docker build` has no secrets and compiles
# normally.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    --mount=type=secret,id=ACTIONS_RUNTIME_TOKEN \
    --mount=type=secret,id=ACTIONS_RESULTS_URL \
    set -eu; \
    if [ -s /run/secrets/ACTIONS_RUNTIME_TOKEN ]; then \
      export ACTIONS_RUNTIME_TOKEN="$(cat /run/secrets/ACTIONS_RUNTIME_TOKEN)"; \
      export ACTIONS_RESULTS_URL="$(cat /run/secrets/ACTIONS_RESULTS_URL)"; \
      export ACTIONS_CACHE_SERVICE_V2=on SCCACHE_GHA_ENABLED=true SCCACHE_GHA_VERSION=docker-release \
        RUSTC_WRAPPER=sccache CMAKE_C_COMPILER_LAUNCHER=sccache CMAKE_CXX_COMPILER_LAUNCHER=sccache \
        CARGO_INCREMENTAL=0; \
      if ! sccache --start-server; then \
        echo "sccache could not start; building without it" >&2; \
        unset RUSTC_WRAPPER CMAKE_C_COMPILER_LAUNCHER CMAKE_CXX_COMPILER_LAUNCHER; \
      fi; \
    fi; \
    cargo build --release --locked -p app; \
    cp target/release/aqrgo-crm /aqrgo-crm; \
    if [ -n "${RUSTC_WRAPPER:-}" ]; then sccache --show-stats; sccache --stop-server || true; fi

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && apt-get clean \
 && useradd --system --uid 10001 app \
 && mkdir -p /data/erasures && chown app /data/erasures && chmod 700 /data/erasures
COPY --from=build /aqrgo-crm /usr/local/bin/aqrgo-crm
USER app
ENV PORT=8080 RUST_LOG=info,sqlx=warn
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=20s CMD curl -fsS http://localhost:8080/healthz || exit 1
CMD ["aqrgo-crm"]
