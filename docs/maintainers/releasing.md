# Releasing Parachute

A release is a git tag `vX.Y.Z` on `main`. Pushing the tag starts
`.github/workflows/release.yml`, which builds and publishes:

| File | What it is |
|---|---|
| `parachute-X.Y.Z-x86_64-linux.tar.gz` | The `parachute` binary, `install.sh`, `LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES` (the notices of the crates in the binaries), `README.md`. Built on Ubuntu 24.04, so it needs glibc 2.39 or newer; it also carries `parachute-settings`, the Settings window (GTK 4 + libadwaita). It does not carry `libasound.so.2`: the binary uses the system's (alsa-lib). |
| `parachute-X.Y.Z-aarch64-linux.tar.gz` | The same for 64-bit ARM. If this build fails, the release is still published without it. |
| `parachute-X.Y.Z.apk` | The Android app (arm64-v8a and x86_64), release build, signed with your key. |
| `SHA256SUMS` | Checksums of the files above. `install.sh` checks its download against it. |

Without the signing secrets the APK is signed with a debug key and is named
`parachute-X.Y.Z-debug-signed.apk`, and the release notes say so.

`install.sh` at the repository root always downloads the **latest** release, so
`curl -fsSL https://raw.githubusercontent.com/mutex-solutions/parachute/main/install.sh | sh`
works as soon as the first release exists.

## One-time setup

### 1. Create the Android signing key

Android only updates an app when the new APK is signed with the same key. Create
the key once, keep it for the life of the app, and keep a backup outside GitHub
(a password manager works). If it is lost, users must uninstall before they can
install a newer version.

```sh
keytool -genkeypair -v \
  -keystore parachute-release.jks -storetype PKCS12 \
  -alias parachute -keyalg RSA -keysize 4096 -validity 10000 \
  -dname "CN=Parachute, O=Mutex Solutions"
```

`keytool` asks for a password. With PKCS12 the store password and the key
password are the same one. Do not put the file in the repository (`*.keystore`
and `*.jks` are ignored by git).

### 2. Who can release

Every admin of the repository can release: push a tag, or start the workflow by hand.
Nobody has to approve a run. A tag that passes the checks is built, signed and published.

What the workflow checks by itself:

- **The commit must be on `main`.** `scripts/check-release-commit.sh` fails the first job
  otherwise. This stops mistakes, not an attacker: somebody who can push can also change
  the workflow on their own commit.
- **The tag must match the version** in `Cargo.toml`.

What the repository settings do, and do not do:

- `main` has a ruleset: no force push, no deletion, and changes go through a reviewed pull
  request. Two maintainers can bypass it.
- There is no ruleset for tags. Everyone with write access can create, move or delete one.
- The signing secrets are **repository secrets**. The job "Sign the APK" names the
  environment `release`, but that environment has no reviewers and holds no secrets, so it
  does not hold a run back.
- "Immutable releases" is off, so everyone with write access can replace the files of a
  release that is already out.

So write access to this repository is access to the signing key: a workflow on any branch
of it can read a repository secret. Give write access only to people you would give the key
to. Workflows of pull requests from forks do not get the secrets.

Before you push a tag, check that it is on the commit you mean and that CI is green there.

### 3. Add the four secrets to the repository

```sh
base64 -w0 parachute-release.jks | gh secret set ANDROID_KEYSTORE_B64 --repo mutex-solutions/parachute
gh secret set ANDROID_KEYSTORE_PASSWORD --repo mutex-solutions/parachute   # asks for the value
gh secret set ANDROID_KEY_ALIAS --repo mutex-solutions/parachute --body parachute
gh secret set ANDROID_KEY_PASSWORD --repo mutex-solutions/parachute        # the same password for PKCS12
```

| Secret | Value |
|---|---|
| `ANDROID_KEYSTORE_B64` | The keystore file, base64-encoded on one line. |
| `ANDROID_KEYSTORE_PASSWORD` | The keystore password. |
| `ANDROID_KEY_ALIAS` | The alias given to `keytool` (`parachute` above). |
| `ANDROID_KEY_PASSWORD` | The key password. |

The APK is built with the debug key in one job, which runs third-party actions, build
scripts and Gradle plugins and never sees the secrets. A second job signs it
(`scripts/sign-apk.sh`): it runs only GitHub's own actions, only its signing step gets the
secrets, and the keystore file is deleted when that step ends. Nothing about the key is in git.

Write down the key's fingerprint, to compare with what the release job prints
("Sign and check the APK" step):

```sh
keytool -list -v -keystore parachute-release.jks -alias parachute | grep SHA256
```

### 4. Nothing else

The workflow uses the built-in `GITHUB_TOKEN` to create the release. Actions are
pinned to commit SHAs; `.github/dependabot.yml` proposes updates weekly.

## Cut a release

1. Set the version. It lives in one place, `[workspace.package] version` in
   `Cargo.toml`; the Android app takes its `versionName` from it (and
   `versionCode` = major × 10000 + minor × 100 + patch, so each part stays below 100).

   ```sh
   $EDITOR Cargo.toml          # version = "0.2.0"
   cargo check                 # updates Cargo.lock
   git commit -am "Release 0.2.0"
   ```

2. Check it locally (optional, a few minutes):

   ```sh
   cargo test --workspace --locked
   cargo install --locked cargo-about --features cli   # once: writes THIRD-PARTY-LICENSES
   scripts/test-release.sh             # the rules above still hold in release.yml
   scripts/package-linux.sh            # dist/parachute-0.2.0-x86_64-linux.tar.gz
   scripts/test-install.sh dist        # installs and uninstalls in a throwaway home
   ```

3. Tag and push:

   ```sh
   git push origin main
   git tag v0.2.0
   git push origin v0.2.0
   ```

   The tag must be `v` + the `Cargo.toml` version, or the first job fails and says
   what to change. A tag with a hyphen (`v0.2.0-rc.1`, version `0.2.0-rc.1`)
   becomes a pre-release and is not marked "latest", so `install.sh` keeps
   installing the last full release.

4. Watch it: `gh run watch --repo mutex-solutions/parachute`. About 15 minutes
   on the first run, less with warm caches. Nothing waits for an approval: when it is
   done, the release is public at `https://github.com/mutex-solutions/parachute/releases`.

To build everything without publishing, start the workflow by hand
(Actions → release → Run workflow, or
`gh workflow run release.yml -f tag=v0.2.0 -f draft=true`). It creates a
**draft** release you can inspect, then publish or delete. It must run on a commit of
`main`.

5. Keep the notes with the code, on a branch of `main`:

   ```sh
   { printf '# Parachute 0.2.0\n\n'; gh release view v0.2.0 --json body --jq .body; } > docs/release-notes/v0.2.0.md
   ```

6. Update the docs on the site: see [Docs](README.md#docs).

If a release is bad: `gh release delete v0.2.0 --cleanup-tag`, fix, bump the
patch version and release again. Do not reuse a version that people may have
installed.

## Build the release files locally

```sh
# Linux tarball
scripts/package-linux.sh

# Android release APK, signed with your key
ANDROID_KEYSTORE_FILE=$PWD/parachute-release.jks ANDROID_KEYSTORE_PASSWORD=... \
ANDROID_KEY_ALIAS=parachute ANDROID_KEY_PASSWORD=... android/build.sh release
# -> android/app/build/outputs/apk/release/app-release.apk
```

Without the `ANDROID_*` variables `android/build.sh release` signs with the
debug key and says so. A phone that has a debug-signed or debug build installed
refuses the release-signed APK (`INSTALL_FAILED_UPDATE_INCOMPATIBLE`): uninstall
the old one first (`adb uninstall dev.parachute.android`).

To try the installer against local files, point it at a folder that holds the
tarball and a `SHA256SUMS`:

```sh
(cd dist && sha256sum parachute-* > SHA256SUMS)
PARACHUTE_RELEASE_URL=file://$PWD/dist sh install.sh
```

## The AUR package (`parachute-bin`)

`packaging/aur/` holds a `PKGBUILD` that installs the release tarball under
`/usr`, with the `parachute-listen` wrapper, a udev rule for `/dev/uinput` and
the docs. It is not published. To publish it, once:

1. Create an AUR account, add your SSH key, and clone the empty package:
   `git clone ssh://aur@aur.archlinux.org/parachute-bin.git`

After every release:

```sh
gh release download v0.2.0 --repo mutex-solutions/parachute --pattern SHA256SUMS --dir dist
scripts/aur-update.sh 0.2.0 dist/SHA256SUMS   # sets pkgver and the checksums
cp packaging/aur/* ../parachute-bin/
cd ../parachute-bin
makepkg -f            # builds the package; check it installs: sudo pacman -U parachute-bin-*.pkg.tar.zst
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO parachute-bin.install parachute-listen 70-parachute-uinput.rules
git commit -m "parachute-bin 0.2.0" && git push
```

Omarchy users can then install it with `omarchy-pkg-aur-add parachute-bin`
(or `yay -S parachute-bin`).

## What CI checks on every pull request

`.github/workflows/ci.yml`: `cargo fmt`, `clippy -D warnings` and the tests;
`shellcheck` on the scripts; `scripts/test-release.sh` (which commits may be released, which
steps of the workflow see the signing secrets; it does not look at the repository settings); a Linux tarball built and installed with
`scripts/test-install.sh`; and the Android debug APK (uploaded as an artifact).
