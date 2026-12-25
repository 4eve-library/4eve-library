# syntax=docker/dockerfile:1
# 4Eve Library node: the `4eve` command and local library node, with the static web app.
#
# Build from the repository root (the context must be the repository):
#   docker build -f deploy/docker/Dockerfile -t 4eve-library:dev .
#   docker build -f deploy/docker/Dockerfile --platform linux/arm64 -t 4eve-library:dev-arm64 .
# The ARM64 image is cross-compiled on the build machine; running it on x86-64 needs emulation.
#
# Run (see deploy/README.md): the node runs as an unprivileged user, the root filesystem can be
# read-only, and all state lives in the /library volume.

ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=22
ARG DEBIAN_RELEASE=bookworm

# Static web app: architecture independent, built once on the build machine.
FROM --platform=$BUILDPLATFORM node:${NODE_VERSION}-${DEBIAN_RELEASE}-slim AS web
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0 NEXT_TELEMETRY_DISABLED=1 CI=1
WORKDIR /src
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml turbo.json ./
COPY apps/web/package.json apps/web/package.json
COPY packages packages
RUN pnpm install --frozen-lockfile
COPY apps/web apps/web
RUN pnpm --filter @4eve/web build

# The `4eve` binary, compiled for the target architecture on the build machine.
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-${DEBIAN_RELEASE} AS build
ARG TARGETARCH
RUN if [ "$TARGETARCH" = "arm64" ] && [ "$(dpkg --print-architecture)" != "arm64" ]; then \
        apt-get update && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
        && rm -rf /var/lib/apt/lists/*; \
    fi
WORKDIR /src
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates crates
COPY tools/recovery tools/recovery
COPY fixtures/recovery fixtures/recovery
RUN case "$TARGETARCH" in \
        amd64) target=x86_64-unknown-linux-gnu ;; \
        arm64) target=aarch64-unknown-linux-gnu ;; \
        *) echo "unsupported architecture $TARGETARCH" >&2; exit 1 ;; \
    esac \
    && if [ "$target" = aarch64-unknown-linux-gnu ] && [ "$(dpkg --print-architecture)" != "arm64" ]; then \
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
               CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
               AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar; \
    fi \
    && rustup target add "$target" \
    && RUSTFLAGS="--remap-path-prefix=/src=/build --remap-path-prefix=$CARGO_HOME=/cargo --remap-path-prefix=$RUSTUP_HOME=/rustup" \
       cargo build --profile reproducible --locked -p four_eve_cli --target "$target" \
    && install -m 0755 "target/$target/reproducible/4eve" /usr/local/bin/4eve

FROM debian:${DEBIAN_RELEASE}-slim
LABEL org.opencontainers.image.title="4Eve Library node" \
      org.opencontainers.image.description="Verifiable, recoverable public digital library node (4eve CLI and web app)"
RUN groupadd --system --gid 10001 library \
    && useradd --system --uid 10001 --gid library --home-dir /library --shell /usr/sbin/nologin library \
    && mkdir -p /library /opt/4eve/web \
    && chown library:library /library
COPY --from=build /usr/local/bin/4eve /usr/local/bin/4eve
COPY --from=web /src/apps/web/out /opt/4eve/web
COPY tools/recovery /opt/4eve/recovery
USER library:library
WORKDIR /library
VOLUME ["/library"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 CMD ["4eve", "probe", "--url", "http://127.0.0.1:8080"]
ENTRYPOINT ["4eve"]
# --allow-remote lets the node answer outside the container; publish the port on 127.0.0.1 or
# behind an HTTPS reverse proxy (deploy/README.md). The node answers only to known host names:
# add --host-name for another published port or the proxy's public name. Add --share to serve
# the bundle view to partner nodes.
CMD ["serve", "--root", "/library/workspace", "--web", "/opt/4eve/web", "--listen", "0.0.0.0:8080", "--allow-remote", "--host-name", "127.0.0.1:8080", "--host-name", "localhost:8080"]
