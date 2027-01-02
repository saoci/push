# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS web
WORKDIR /build/frontend
COPY frontend/package*.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm test && npm run build

FROM rust:1.100.1-alpine AS source
RUN apk add --no-cache build-base
WORKDIR /build/backend
COPY backend/ ./
COPY --from=web /build/frontend/dist ../frontend/dist
ARG GATEWAY_RELEASE_TAG
ENV GATEWAY_RELEASE_TAG=${GATEWAY_RELEASE_TAG}

FROM source AS test
RUN cargo test --locked --no-run
CMD ["cargo", "test", "--locked", "--offline"]

FROM source AS build
# Explicit --target keeps the static CRT flag off host-side procedural macros.
RUN target="$(rustc -vV | sed -n 's/^host: //p')" \
    && TARGET_CFLAGS="-Oz -fno-unwind-tables -fno-asynchronous-unwind-tables" \
       RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --target "$target" \
    && cp "target/$target/release/gateway" /gateway \
    && ! readelf -l /gateway | grep -q INTERP \
    && mkdir -m 700 /data

# Pin the packer and verify both its archive and the packed binary.
FROM build AS packed
ARG PACK=1
RUN set -eu; \
    if [ "$PACK" = 1 ]; then \
      case "$(uname -m)" in \
        aarch64) arch=arm64; set -- --best --lzma; sha=e227cff8f0458b9754c9fa8747d094237b34be0ad5466d6fc89d7cee542963a8 ;; \
        x86_64) arch=amd64; set -- --ultra-brute; sha=a559745c9de96101f77cab4a71c396556181b748fcade73e51cc5a6268dcecad ;; \
        *) echo "Unsupported UPX platform, use --build-arg PACK=0" >&2; exit 1 ;; \
      esac; \
      apk add --no-cache curl xz; \
      name="upx-5.3.1-${arch}_linux"; \
      curl -fsSL --retry 3 "https://github.com/upx/upx/releases/download/v5.3.1/$name.tar.xz" -o /tmp/upx.tar.xz; \
      echo "$sha  /tmp/upx.tar.xz" | sha256sum -c -; \
      tar -xJf /tmp/upx.tar.xz -C /tmp "$name/upx"; \
      "/tmp/$name/upx" "$@" /gateway; \
      "/tmp/$name/upx" -t /gateway; \
    fi

FROM scratch
LABEL org.opencontainers.image.source="https://github.com/saoci/gateway" \
      org.opencontainers.image.licenses="MIT"
COPY --from=build --chown=65532:65532 /data /data
COPY --from=packed /gateway /gateway
# Initialize the bind mount, then drop to 65532:65532 before starting Tokio.
ENV DATA_DIR=/data BIND_ADDR=0.0.0.0
EXPOSE 3000
ENTRYPOINT ["/gateway", "--container"]
