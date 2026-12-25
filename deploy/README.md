# Deployment recipes

Recipes for running a 4Eve Library node. None of them holds secrets: signing keys stay in
the workspace's `keys/` directory or on custodians' own devices and are never needed to serve
a library. What was actually exercised, and where, is recorded in `docs/STATUS.md`
("Platform test matrix").

| Recipe | Files | Exercised here |
| --- | --- | --- |
| Container image (x86-64, ARM64) | `docker/Dockerfile`, `docker/Dockerfile.dockerignore` | built and run on Docker Desktop (Linux VM, x86-64); the ARM64 image is cross-compiled and was run only under QEMU emulation |
| Docker Compose, one node | `docker/compose.yaml` | see `docs/STATUS.md` |
| systemd service (Linux server or appliance) | `systemd/4eve-node.service`, `systemd/4eve-node.env.example` | `systemd-analyze verify` and `security` (exposure 1.4) on Ubuntu 24.04; the same sandbox settings applied to a running node as a transient user unit |
| Native binaries | `cargo build --release -p four_eve_cli` | Windows 11 x64 and Ubuntu 24.04 x64 (WSL2) |

## Container

```sh
docker build -f deploy/docker/Dockerfile -t 4eve-library:dev .            # from the repository root
docker volume create library
docker run --rm -v library:/library 4eve-library:dev init --root /library/workspace
docker run -d --name 4eve --read-only --tmpfs /tmp --cap-drop ALL \
  --security-opt no-new-privileges -p 127.0.0.1:8080:8080 -v library:/library 4eve-library:dev \
  serve --root /library/workspace --web /opt/4eve/web --listen 0.0.0.0:8080 --allow-remote \
  --host-name 127.0.0.1:8080 --host-name localhost:8080
docker exec 4eve 4eve probe --url http://127.0.0.1:8080                   # exit 0 when healthy
```

* The image runs as the unprivileged user `library` (uid 10001); the root filesystem can be
  read-only. All state is in the `/library` volume: the workspace at `/library/workspace`.
* The node listens on `0.0.0.0:8080` *inside* the container with `--allow-remote`; publish it
  on `127.0.0.1` as above and put an HTTPS reverse proxy in front for readers elsewhere
  (`docs/OPERATOR.md`). The node answers only to host names it knows: name the published
  address with `--host-name` (as above; the image's default command covers port 8080 on this
  machine) and the proxy's public name, for example `--host-name library.example.org`. Add `--share` to the command to serve the read-only bundle view to
  partner nodes, `--follow-interval <seconds>` to keep followed collections current.
* Every `4eve` command runs the same way, for example a demo library:
  `docker run --rm -v library:/library 4eve-library:dev demo --workdir /library/demo`, then
  serve it with `serve --root /library/demo/library --web /opt/4eve/web --listen 0.0.0.0:8080 --allow-remote`.
* The image carries the independent recovery tools in `/opt/4eve/recovery` (Python is not
  installed in the image; copy them out with `docker cp`).
* Health: `HEALTHCHECK` runs `4eve probe` (`/api/v1/health`); `4eve probe --ready` asks
  `/api/v1/ready`. Neither needs curl or a shell in the image.
* ARM64 (for example a Raspberry Pi 4B with an external SSD):
  `docker build -f deploy/docker/Dockerfile --platform linux/arm64 -t 4eve-library:dev-arm64 .`
  cross-compiles on the build machine. It has been run only under emulation here; real ARM64
  hardware has not been exercised.
* Backups: stop the container or run `4eve export` inside it, then back up the volume. A
  browser cache or a container layer is never a preservation copy.

## systemd

Install steps are at the top of `systemd/4eve-node.service`. The unit runs the node as the
`library` user with no capabilities, a read-only system (`ProtectSystem=strict`), writes only to
`/var/lib/4eve`, a system-call filter (`@system-service` without `@privileged`) and no
write-and-execute memory. Settings live in `/etc/4eve/node.env` (template:
`systemd/4eve-node.env.example`). Check it with `systemd-analyze security 4eve-node` and
`4eve probe`.

## Upgrades and rollback

Install a new binary next to the old one, stop the node, swap, start, and check `4eve probe` and
`4eve doctor`. The workspace database migrates forward on first open, each step in one
transaction (`PRAGMA user_version`); an older binary refuses a newer workspace
(`SCHEMA_UNSUPPORTED_VERSION`) instead of misreading it. Rolling back the binary therefore
means restoring the workspace backup taken before the upgrade: back up `workspace/` (or keep a
verified `4eve export`) first. Published bundles are not affected by workspace migrations.
Signed application updates are described in `docs/OPERATOR.md` (application updates).
