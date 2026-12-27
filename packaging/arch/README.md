<!-- SPDX-License-Identifier: Apache-2.0 -->

# Sash's Arch packages

The plan and its reasons: docs/arch-packages-investigation.md. This is its step 1: the
packages are built and checked here; nothing is signed, uploaded or installed.

```sh
tools/build-packages.sh OUTDIR            # from HEAD, in a container (podman, no root)
tools/check-packages.sh OUTDIR            # the files, then an install in a container
tools/build-packages.sh OTHER             # once more, for:
tools/check-packages.sh --compare OUTDIR OTHER
```

- `Containerfile`: Arch's own image, its packages and Rust, all pinned. A release moves the
  image's digest and `SNAPSHOT` forward together, so Sash is built against the libraries
  Arch's users have.
- `tools/switch-to-packages.sh`: from tools/install-sash.sh to the packages, and back.
- `tools/vm/arch-iso.sh` and `tools/vm/arch.py`: installing, updating, removing and that switch
  on a new Arch in a virtual machine (tools/vm/README.md).
- What a person types, once the repository is there: `sudo pacman -Syu sash-desktop sash-keyring oo7`
  (docs/try-sash.md; tools/get-sash.sh does it for them). Who already has another keyring
  leaves `oo7` out and keeps it.
- `PKGBUILD`: one build, sorted into packages of one version. The version is in `Cargo.toml`
  (with `Cargo.lock`) and in `pkgver`; they are compared before each build.
- `about.toml`, `about.hbs`: the licence texts of the Rust libraries (cargo-about).
- `packages.py`, `try-install.sh`: the two halves of tools/check-packages.sh.
- A new file in tools/install-sash.sh must also go in the PKGBUILD, or in `LEFT_OUT` in
  `packages.py` with a reason; the check fails until it does.
- `sash-keyring` is built, and needed by `sash-desktop`, only when `keyring/sash.gpg` and `keyring/sash-trusted` are here:
  the owner's public key, step 4. `SASH_THROWAWAY_KEY=1 tools/build-packages.sh OUTDIR` tests it
  with a key made and thrown away in the container. Never give those packages to anyone.

Signing and publishing are the owner's: docs/release.md. `tools/test-release.sh` tries all of it
in a container (`try-release.sh`) with throwaway keys, a real sshd and a real pacman; the server's
files are in packaging/server.

Images, crates and downloaded packages are kept in ~/.cache/sash/arch-packages
(`SASH_PACKAGES_CACHE`), apart from your own podman images.
