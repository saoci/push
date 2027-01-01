# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS web
WORKDIR /build/frontend
COPY frontend/package*.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm run build

FROM rust:1.100.1-alpine AS source
RUN apk add --no-cache build-base
WORKDIR /build/backend
COPY backend/ ./
COPY --from=web /build/frontend/dist ../frontend/dist

FROM source AS test
RUN cargo test --locked

FROM source AS build
# Explicit --target keeps the static CRT flag off host-side procedural macros.
RUN target="$(rustc -vV | sed -n 's/^host: //p')" \
    && RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --target "$target" \
    && cp "target/$target/release/push" /push \
    && ! readelf -l /push | grep -q INTERP \
    && mkdir -m 700 /data

FROM scratch
LABEL org.opencontainers.image.source="https://github.com/saoci/push" \
      org.opencontainers.image.licenses="MIT"
COPY --from=build --chown=65532:65532 /data /data
COPY --from=build /push /push
USER 65532:65532
ENV DATA_DIR=/data
EXPOSE 3000
ENTRYPOINT ["/push"]
