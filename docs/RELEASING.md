# Releasing

One GitHub Actions workflow (`.github/workflows/pipeline.yml`) tests every push and pull request, and releases when the version in `Cargo.toml` has no release yet. The release builds wait on that same run's tests, so nothing is tested twice, and the tag is created at the commit that was tested and built.

| What you do | Result |
|---|---|
| Push to `main` with a new version in `Cargo.toml` (say `1.8.3`) | Tests, then the release `v1.8.3` and its tag |
| Push to `main` without changing the version | Tests only |
| Run the workflow by hand on `main` with `rc` = `rc.1` | Tests, then the pre-release `v1.8.3-rc.1` (offered only to people who installed a test version) |
| Open a pull request | Tests only |

## Steps

1. Set the version in `Cargo.toml` under `[workspace.package]`, for example `version = "1.8.3"`. Run `cargo check` so `Cargo.lock` updates, then commit.
2. Push to `main`. There's no tag to push: the workflow creates it when the release is published. If a test fails, nothing is built or tagged; fix it and push again.

   To try the packages first, run the workflow by hand (Actions → pipeline → Run workflow) on `main` with `rc` set to `rc.1`, test the downloads, then push the version for everyone.
3. The workflow runs these steps:
   1. It reads the version from `Cargo.toml` and checks whether `v<version>` (or `v<version>-<rc>`) already exists. Only a push to `main`, or a release candidate run by hand on `main`, whose tag doesn't exist yet, releases.
   2. It runs the tests once on Linux, Windows and macOS (Intel), with clippy and rustfmt. On Windows it also starts the real update helper the way an automatic update does (a hidden console), so an update that couldn't run on users' PCs, as in 1.4.0, stops the release.
   3. For a release, it builds the packages (macOS on the Intel runner, which has always been available; GitHub's free Apple silicon runners often weren't):

      | Platform | Files |
      |---|---|
      | macOS | A universal `.dmg` and `.zip` (Apple silicon and Intel) |
      | Windows | An Inno Setup installer (`-setup.exe`: Start menu entries, uninstaller, a license page with the disclaimer that must be accepted, and the printer's WinUSB driver through `wdi-simple` from [libwdi](https://github.com/pbatard/libwdi) 1.5.1, built in the workflow) a one-line PowerShell installer (`install.ps1`: `irm …/install.ps1 | iex` downloads that release's zip, checks it against `SHA256SUMS.txt`, installs per user with Start menu entries and a Settings → Apps uninstaller, and offers the driver step; the workflow tests an install and uninstall), and a portable `.zip`, each holding `OpenDTF.exe`, `cli\opendtf.exe`, the disclaimer and a WinUSB driver note |
      | Linux | An `.AppImage`, a `.deb` and a `.tar.gz`, each for x86_64 and aarch64 |
   4. It runs each new build's own updater (`opendtf-app --self-test-update`) on Windows, macOS and Linux (x86_64 and aarch64): the update check against GitHub's releases, then the newest published stable release's package downloaded through GitHub's redirects and verified with the build's key, without installing. If it fails, nothing is published.
   5. It signs `SHA256SUMS.txt` for automatic updates (`SHA256SUMS.txt.sig`, see below). Without the signing key a stable tag fails here; a pre-release only warns.
   6. It publishes a GitHub release with all of them, `SHA256SUMS.txt` and its signature, and notes generated from the merged pull requests.

## Update signing key (one-time setup)

OpenDTF 1.4 and later install updates by themselves (on Windows from 1.5: 1.4.0's Windows helper didn't start), but only a release whose `SHA256SUMS.txt` carries a valid [minisign](https://jedisct1.github.io/minisign/) signature (Ed25519) from the project's key, with `opendtf-release <tag> SHA256SUMS.txt` as its trusted comment. The app embeds the public key from `crates/opendtf-app/update-key.pub`: the OpenDTF release signing key, Ed25519, key ID `E997351CAA947066` (installed for 1.4). A build without a key there never downloads or installs anything (it only says a release is out), and stable tags can't be released.

The steps below are how that key was set up, and how to replace it.

1. On a trusted machine (not in the repository folder), install minisign (`brew install minisign`, `apt install minisign` or [its releases](https://github.com/jedisct1/minisign/releases)) and make the key pair, with a strong password:

   ```sh
   minisign -G -E -p opendtf-update.pub -s opendtf-update.key -c "OpenDTF update signing key"
   ```

   `-E` makes an Ed25519 key. minisign 2 makes post-quantum (SLH-DSA) keys by default, which the app's verifier and the release workflow's signer (Ubuntu's minisign 0.11) don't read. A minisign 0.11 has no `-E` and always makes Ed25519 keys. The public key line starts with `RW`.

2. Put the public key in the app: replace the whole of `crates/opendtf-app/update-key.pub` with `opendtf-update.pub` (two lines: `untrusted comment: …` and the key). Update `RELEASE_KEY_ID` in `update_verify.rs` (the test `the_embedded_key_is_the_release_ed25519_key` checks the key is Ed25519 with that ID), and commit.
3. Add two repository secrets (Settings → Secrets and variables → Actions):

   | Secret | Value |
   |---|---|
   | `OPENDTF_UPDATE_SIGNING_KEY` | The whole of `opendtf-update.key` (`pbcopy < opendtf-update.key`) |
   | `OPENDTF_UPDATE_SIGNING_PASSWORD` | Its password |

4. Keep `opendtf-update.key` and its password offline (a password manager or an encrypted backup), and delete other copies. **Never commit the secret key.** Anyone with it and the password can make updates every OpenDTF installs.

The workflow writes the key to a private temp file, signs with `minisign -S -s KEY -m dist/SHA256SUMS.txt -x dist/SHA256SUMS.txt.sig -t "opendtf-release $TAG SHA256SUMS.txt"`, removes the key, and checks the signature with the committed `update-key.pub`, so a release the app wouldn't accept fails before it is published. To check a release by hand:

```sh
minisign -V -p crates/opendtf-app/update-key.pub -m SHA256SUMS.txt -x SHA256SUMS.txt.sig
sha256sum -c --ignore-missing SHA256SUMS.txt
```

**Changing the key** (lost or leaked): make a new pair, release a version whose `update-key.pub` holds the new key, signed with the old key while it is still trusted. Installs older than that release only accept the old key; with a leaked key, tell users to update by hand.

## macOS signing and notarization (one-time setup)

With these six repository secrets set, the release signs the app with your **Developer ID** and has Apple **notarize** it, so it opens on any Mac without a warning. Without them, the app is signed ad hoc, and users right-click it → Open the first time.

### 1. Create a Developer ID Application certificate
1. Open **Keychain Access** → Certificate Assistant → *Request a Certificate From a Certificate Authority*. Enter your email, choose *Saved to disk*, and save the `.certSigningRequest` file.
2. Go to [developer.apple.com](https://developer.apple.com/account/resources/certificates/add) → Certificates → **+** → *Developer ID Application*. Upload the request, then download the certificate.
3. Double-click the certificate to add it to your login keychain.
4. In Keychain Access → *My Certificates*, right-click **Developer ID Application: …** → *Export*. Save it as `.p12` with a strong password.

### 2. Create an App Store Connect API key (for notarization)
1. Go to [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api) → Users and Access → Integrations → **App Store Connect API** → *Team Keys* → **+**.
2. Name it "OpenDTF notarization" and give it the **Developer** role.
3. Download the `AuthKey_XXXXXXXXXX.p8` file. Apple lets you download it only once.
4. Note the **Key ID** and the **Issuer ID** shown on that page.

### 3. Add the GitHub secrets
Go to github.com/Astryx-Labs/opendtf → Settings → Secrets and variables → Actions → *New repository secret*:

| Secret | Value |
|---|---|
| `MACOS_CERTIFICATE_P12` | `base64 -i DeveloperID.p12 \| pbcopy`, then paste |
| `MACOS_CERTIFICATE_PASSWORD` | The `.p12` password |
| `MACOS_SIGN_IDENTITY` | The certificate's full name, e.g. `Developer ID Application: Astryx Labs (ABCDE12345)`. `security find-identity -v -p codesigning` lists it. |
| `APPLE_API_KEY_P8` | `base64 -i AuthKey_XXXXXXXXXX.p8 \| pbcopy`, then paste |
| `APPLE_API_KEY_ID` | The Key ID |
| `APPLE_API_ISSUER_ID` | The Issuer ID |

Then delete the local `.p12` and `.p8` copies, or keep them in a password manager.

### Signing and notarizing locally

```sh
MACOS_SIGN_IDENTITY="Developer ID Application: … (TEAMID)" NOTARIZE=1 \
APPLE_API_KEY_PATH=~/keys/AuthKey_XXXXXXXXXX.p8 APPLE_API_KEY_ID=… APPLE_API_ISSUER_ID=… \
UNIVERSAL=1 packaging/macos/build.sh
```

Notarization usually takes a few minutes per submission. Both the app and the dmg are submitted, and both are stapled, so they also open offline.

## Not done yet

- **Windows signing:** the installer and `.exe` files aren't code-signed, so SmartScreen may warn. Signing needs an Authenticode certificate (for example Azure Trusted Signing).
- **Windows app icon:** the shortcuts use `OpenDTF.ico`, but the `.exe` itself doesn't embed the icon yet.
