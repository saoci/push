# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS web-deps
WORKDIR /build/frontend
COPY frontend/package*.json ./
RUN npm ci --no-audit --no-fund

FROM web-deps AS web
COPY frontend/ ./
RUN npm test && npm run build

FROM rust:1.100.1-alpine AS deps
RUN apk add --no-cache build-base
WORKDIR /build/backend
COPY backend/Cargo.toml backend/Cargo.lock ./
# Cargo needs a target to compile dependencies. Remove the placeholder package
# from each profile before copying in the real source and release tag.
RUN mkdir src && echo 'fn main() {}' > src/main.rs

FROM deps AS test-deps
RUN cargo test --locked --no-run && cargo clean -p gateway

FROM test-deps AS test
COPY backend/build.rs ./
COPY backend/src/ ./src/
COPY --from=web /build/frontend/dist ../frontend/dist
ARG GATEWAY_RELEASE_TAG
ENV GATEWAY_RELEASE_TAG=${GATEWAY_RELEASE_TAG}
RUN cargo test --locked --offline --no-run
CMD ["cargo", "test", "--locked", "--offline"]

FROM deps AS release-deps
# Explicit --target keeps the static CRT flag off host-side procedural macros.
ENV RUSTFLAGS="-C target-feature=+crt-static"
RUN target="$(rustc --print host-tuple)" \
    && cargo build --release --locked --target "$target" \
    && cargo clean --release --target "$target" -p gateway

FROM release-deps AS build
COPY backend/build.rs ./
COPY backend/src/ ./src/
COPY --from=web /build/frontend/dist ../frontend/dist
ARG GATEWAY_RELEASE_TAG
RUN target="$(rustc --print host-tuple)" \
    && cargo build --release --locked --offline --target "$target" \
    && cp "target/$target/release/gateway" /gateway \
    && ! readelf -l /gateway | grep -q INTERP \
    && mkdir -m 700 /data

FROM scratch AS runtime
LABEL org.opencontainers.image.source="https://github.com/saoci/gateway" \
      org.opencontainers.image.licenses="MIT"
COPY --from=build --chown=65532:65532 /data /data
COPY --from=build /gateway /gateway
# Initialize the bind mount, then drop to 65532:65532 before starting Tokio.
ENV DATA_DIR=/data BIND_ADDR=0.0.0.0
EXPOSE 3000
ENTRYPOINT ["/gateway", "--container"]
