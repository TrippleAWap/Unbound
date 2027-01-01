# VRChat avatar upload protocol

How a built avatar bundle (`.vrca`) is pushed to VRChat (PLAN §6 D1, Phase 7): authentication,
the avatar record, and the file API. Building the bundle itself is Phase 5.

Status: **login is implemented and verified live.** The whole upload (avatar record, file
versions, simple and multipart S3 parts, retries and cleanup) is implemented as a port of the
SDK's own code (`crates/vrchat-api/src/uploader.rs`) and tested end to end against a fake API;
the live transport is `Session` behind the `upload` feature, driven by `avatar::upload` (the
editor's Upload panel and the MCP server's `upload_avatar`) and the `upload_avatar` example.
**Live uploads work** (new avatars, 2026-12-28). The protocol and the signature format come from
the **VRChat SDK's own source** (`com.vrchat.base` 3.10.7: `Editor/.../API/VRCApi.cs`, `VRCFile.cs`,
`VRCTools.cs`, `Runtime/.../Scripts/ApiFileHelper.cs`, and the bundled
`Runtime/.../librsync/librsync.net.dll`), not guessed.

## 1. Authentication

Base URL `https://api.vrchat.cloud/api/1`. Sign in by reusing the session the VRChat desktop app
stored (`crates/vrchat-api/src/cookies.rs`): the `auth` and `twoFactorAuth` cookies from
`%LOCALAPPDATA%Low\VRChat\VRChat\Cookies\Library`.

The `auth` cookie is a **client-derived token**. `GET /auth/user` with it alone returns
`400 "Using a client-derived token outside of client"`. It is accepted only when the request also
presents as the client:

| header | value | source |
|---|---|---|
| `User-Agent` | `VRC.Core.BestHTTP` | required; a generic UA → 400 |
| `X-MacAddress` | the `macAddress` claim of the `twoFactorAuth` JWT (40-hex) | binds the token to the install |
| `X-Platform` | `standalonewindows` | build identity |
| `X-Client-Version` | `2026.4.2p1-1954--Release` | version-gated; update per client build |
| `X-GameServer-Version` | `Release_1936` | |
| `X-Unity-Version` | `6000.0.67f1-DWR` | note the `-DWR` suffix |
| `X-Store` | `steam` | |
| `X-VRC-Client-Framework` | `unity` | |

Verified live against `GET /auth/user` (returns `displayName`, `id`) and
`GET /avatars?user=me`. `X-Client-Version`/`X-Unity-Version` track the shipped build and need
updating when VRChat ships a new client.

The SDK itself signs in on its own (not with the client's token) and sends `User-Agent:
VRC.Core.BestHTTP`, `X-MacAddress` (its device id), `X-SDK-Version`, `X-Platform`,
`X-Unity-Version` and `Accept: application/json`; cookies go only to the API host, never to the
presigned storage URLs. We send the client headers above with the client's session, and the API
accepts new avatars from it.

## 1a. The avatar record

A **new** avatar (`CreateAvatarRecord`, then `CreateNewAvatar`):

1. `POST /avatars` `{ name, description, tags, releaseStatus, platform, unityVersion,
   assetVersion: 1 }` reserves an id (`avtr_…`) with `pendingUpload: true`.
2. The bundle is built with that id as its PipelineManager `blueprintId` (the SDK reserves
   first for exactly this).
3. `GET /avatars/{id}` must still say `pendingUpload`; then the bundle and a thumbnail are each
   uploaded as a **new** file (§2), and
4. `PUT /avatars/{id}` `{ name, description, assetUrl, imageUrl, tags, releaseStatus, platform,
   unityVersion, assetVersion: 1 }` (plus `primaryStyle`/`secondaryStyle` when set) links them.

An **existing** avatar (`UpdateAvatarBundle`): `GET /avatars/{id}`, take the file id from its
newest `unityPackages` entry for the platform (else `assetUrl`), upload a new version of that
file, then `PUT /avatars/{id}` `{ assetUrl, platform, unityVersion, assetVersion: 1 }`. A new
thumbnail (`UpdateAvatarImage`): the same against `imageUrl`, then `PUT { imageUrl }`.

Its **name, description and visibility** change without a build: `PUT /avatars/{id}` with only
the fields that change (`avatar::upload::change`).

Values: `platform` = `standalonewindows`, `unityVersion` = `2022.3.22f1`, `releaseStatus` =
`private` / `public`. File record names are `Avatar - {name} - Asset bundle - {unityVersion}_1_
standalonewindows_Release` (and `- Image -` for the thumbnail). The thumbnail is a PNG
(`image/png`).

## 2. File upload flow

For an avatar, upload the bundle as a file, then its rsync signature.

1. `POST /file` `{ name, mimeType, extension }` → a File object with an `id` (`file_…`). Only when
   creating a **new** file; an existing avatar already has one (parse it from the avatar's
   `assetUrl`, `…/file/{fileId}/{version}/file`). `mimeType` is `application/x-avatar`
   (`GetMimeTypeFromExtension(".vrca")` in the SDK); `extension` is `.vrca`.
2. `POST /file/{fileId}` `{ signatureMd5, signatureSizeInBytes, fileMd5, fileSizeInBytes }` → a
   new version. `signature*` required; `file*` present for a full (non-delta) upload. All MD5s are
   **base64** of the raw digest bytes (`Convert.ToBase64String`), same as the S3 `Content-MD5`.
3. For `fileType` = `file`, then `signature`, each only while its status is `waiting`. The
   **server** decides how: the new version's `file.category` / `signature.category` is
   `simple` or multipart.
   - Simple: `PUT /file/{fileId}/{versionId}/{fileType}/start` → `{ url }` (presigned S3);
     `PUT <url>` with the bytes, `Content-Type` = the mime (`application/x-avatar`,
     `application/x-rsync-signature`, `image/png`) and `Content-MD5` = base64 MD5; then
     `PUT …/finish` with **no body**.
   - Multipart: `GET …/{fileType}/status` → `{ nextPartNumber, etags }` (resume point); parts of
     100 MiB, count `max(1, floor(size / 100 MiB))`, the last taking the remainder; for each,
     `PUT …/start?partNumber=n` → `{ url }`, `PUT <url>` with the slice (no content headers),
     keep the response `ETag` without quotes; then `PUT …/finish` `{ etags: [...] }`.
4. `GET /file/{fileId}` again (the SDK waits 5 s first); the version's `file.url` is the URL the
   avatar record takes.

Before step 2 the SDK cleans up: a latest version still `queued` or in `error` is deleted
(`DELETE /file/{fileId}/{version}`). If the latest version holds the same MD5 it is retried
only while `waiting` (else "already uploaded"); a different `waiting` version is deleted. A
failed upload into a file created for it deletes the file (`DELETE /file/{fileId}`). Versions
are numbered by position (`versions.length - 1` is the latest).

`versionId` is an integer ≥ 1. `fileType` ∈ `file | signature | delta` (we use `file` and
`signature`; delta is for incremental re-uploads and is not used for a first upload).

## 3. The rsync signature

VRChat uploads a librsync signature of the bundle so later versions can be deltas. The SDK calls
`librsync.net`'s `Librsync.ComputeSignature` with `MagicNumber.Blake2Signature`,
`BlockLength = 2048`, `StrongSumLength = 32`. Format (`crates/vrchat-api/src/signature.rs`),
big-endian:

```text
u32  magic            0x72730137 = RS_BLAKE2_SIG_MAGIC
u32  block_len        2048
u32  strong_sum_len   32 (full BLAKE2b-256)
per block (file split into block_len chunks; last may be shorter):
  u32            weak_sum     rolling checksum, big-endian
  u8[strong_len] strong_sum   BLAKE2b-256(block)[..strong_len]
```

Weak sum (`librsync.net`'s `Rollsum`, `RS_CHAR_OFFSET` = 31): `s1 = Σ (byteᵢ + 31)`,
`s2 = Σ s1ᵢ`, and `weak = (s2 << 16) | (s1 & 0xFFFF)` as a 32-bit value. Strong sum is unkeyed
BLAKE2b with a 32-byte digest (`Blake2BConfig { OutputSizeInBytes = 32 }`).

Every piece is unit-tested against an authoritative source: BLAKE2b-256 vs Python `hashlib`, the
rollsum vs `librsync.net`'s exact recurrence, and the framing read straight from the library's
`WriteHeader` / `WriteBlock` / `SignatureStream`. The MD4 variant (`0x72730136`) is also
implemented and selectable but is not what VRChat uses.

## 4. The check after an upload

VRChat checks every file after the upload, which has succeeded by then: a refusal only shows in the
game. `GET /analysis/<file id>/<version>/security`, which the game asks before it loads an avatar,
answers `200` with `"success": true` for a file that passed, and `403` ("File forbidden") for one
that was refused. VRChat doesn't say what it looks for. One cause is known: LZMA data in more than
one block (`struct LzmaBlock` in `docs/formats/unity-assetbundle.md`).

## 5. Open questions

- An update of an avatar hasn't been checked live, only new ones.
- The SDK resumes a multipart upload by part number but reads the file from its start; we seek
  to the part's offset (the evident intent).

- The SDK has the user agree to a content ownership statement and records that on VRChat. We
  ask for the same confirmation but send no record. The API takes new avatars without one.

## Implementation map

| piece | path |
|---|---|
| cookie jar parse | `crates/vrchat-api/src/cookies.rs` |
| client-derived headers + login | `crates/vrchat-api/src/lib.rs` |
| MD5 / MD4 / base64 | `crates/vrchat-api/src/digest.rs` |
| rsync signature | `crates/vrchat-api/src/signature.rs` |
| upload planner (no live send) | `crates/vrchat-api/src/upload.rs` |
| upload executor (SDK port, fake-API tests) | `crates/vrchat-api/src/uploader.rs` |
| live transport | `crates/vrchat-api/src/lib.rs` (`impl Transport for Session`, feature `upload`) |
| fake API for tests (feature `fake`) | `crates/vrchat-api/src/fake.rs` |
| build + upload, which avatar to update, limits | `crates/avatar/src/upload.rs` |
| CLI | `crates/vrchat-api/examples/upload_avatar.rs` |
