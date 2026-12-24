FROM node:22-bookworm-slim AS frontend
RUN --mount=type=bind,source=web,target=/src \
    --mount=type=tmpfs,target=/build \
    --mount=type=secret,id=build_ca \
    set -eu; \
    if [ -r /run/secrets/build_ca ]; then export NODE_EXTRA_CA_CERTS=/run/secrets/build_ca; fi; \
    cp -R /src/. /build/; \
    cd /build; \
    npm ci --no-audit --no-fund; \
    npm run build; \
    cp -R dist /out

FROM rust:1.93-slim-bookworm AS backend
# Embed the actual release dependency graph for Trivy's Rust binary analyzer.
RUN --mount=type=secret,id=build_ca \
    set -eu; \
    if [ -r /run/secrets/build_ca ]; then export CARGO_HTTP_SSL_CAINFO=/run/secrets/build_ca CURL_CA_BUNDLE=/run/secrets/build_ca; fi; \
    cargo install --locked --version 0.7.8 cargo-auditable
RUN --mount=type=bind,source=Cargo.toml,target=/src/Cargo.toml \
    --mount=type=bind,source=Cargo.lock,target=/src/Cargo.lock \
    --mount=type=bind,source=crates,target=/src/crates \
    --mount=type=bind,source=.sqlx,target=/src/.sqlx \
    --mount=type=tmpfs,target=/build \
    --mount=type=secret,id=build_ca \
    set -eu; \
    if [ -r /run/secrets/build_ca ]; then \
        export SSL_CERT_FILE=/run/secrets/build_ca \
            CURL_CA_BUNDLE=/run/secrets/build_ca \
            CARGO_HTTP_SSL_CAINFO=/run/secrets/build_ca \
            CARGO_HTTP_PROXY_CAINFO=/run/secrets/build_ca; \
    fi; \
    CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target \
        cargo auditable build --manifest-path /src/Cargo.toml --release --locked; \
    install -D /build/target/release/lichtwerk /out/lichtwerk

FROM debian:trixie-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl ffmpeg libvips-tools libheif-plugin-aomenc \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /app/web /var/cache/gallery \
    && chown 1000:1000 /var/cache/gallery

FROM runtime
LABEL org.opencontainers.image.licenses="AGPL-3.0-only"
COPY --link LICENSE /usr/share/doc/lichtwerk/LICENSE
COPY --link --from=frontend /out/ /app/web/
COPY --link --from=backend /out/lichtwerk /usr/local/bin/lichtwerk
USER 1000:1000
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/lichtwerk"]
CMD ["web"]
