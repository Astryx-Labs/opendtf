# Releasing

Releases are built by GitHub Actions (`.github/workflows/release.yml`) when a [SemVer](https://semver.org) tag is pushed.

| Tag | Result |
|---|---|
| `v1.0.0` | A release |
| `v1.0.0-rc.1` | A pre-release (release candidate) of the version in `Cargo.toml`, built from the same commit the final tag will use |
| `v1.1.0-beta.1` | A pre-release |

## Steps

1. Set the version in `Cargo.toml` under `[workspace.package]`, for example `version = "1.0.0"`. Run `cargo check` so `Cargo.lock` updates, then commit.
2. Tag and push:

   ```sh
   git tag -a v1.0.0 -m "OpenDTF 1.0.0"
   git push origin v1.0.0
   ```

   To try the packages first, push a release candidate (`v1.0.0-rc.1`) from the same commit, test the downloads, then tag `v1.0.0` on that commit.
3. The workflow runs these steps:
   1. It checks that the tag is SemVer and equals the `Cargo.toml` version, or is a pre-release of it (`v1.0.0-rc.1` for `1.0.0`; the packages are then named `1.0.0` and the GitHub release is marked pre-release). Otherwise it stops.
   2. It runs the tests on Linux, macOS and Windows.
   3. It builds the packages:

      | Platform | Files |
      |---|---|
      | macOS | A universal `.dmg` and `.zip` (Apple silicon and Intel) |
      | Windows | An Inno Setup installer (`-setup.exe`: Start menu entries, uninstaller, a license page with the disclaimer that must be accepted, and the printer's WinUSB driver through `wdi-simple` from [libwdi](https://github.com/pbatard/libwdi) 1.5.1, built in the workflow) a one-line PowerShell installer (`install.ps1`: `irm …/install.ps1 | iex` downloads that release's zip, checks it against `SHA256SUMS.txt`, installs per user with Start menu entries and a Settings → Apps uninstaller, and offers the driver step; the workflow tests an install and uninstall), and a portable `.zip`, each holding `OpenDTF.exe`, `cli\opendtf.exe`, the disclaimer and a WinUSB driver note |
      | Linux | An `.AppImage`, a `.deb` and a `.tar.gz`, each for x86_64 and aarch64 |
   4. It publishes a GitHub release with all of them, a `SHA256SUMS.txt`, and notes generated from the merged pull requests.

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
