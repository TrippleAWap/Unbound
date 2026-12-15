# VRChat avatar upload protocol

How a built avatar bundle (`.vrca`) is pushed to VRChat (PLAN §6 D1, Phase 7). This covers
authentication and the file API; building the bundle itself is Phase 5, and creating/updating the
avatar record (so its `assetUrl` points at the new file version) is the caller's job.

Status: **login is implemented and verified live**; the upload flow below is implemented as a
**dry-run planner only** (`crates/vrchat-api/src/upload.rs::plan`) that computes every value and
lays out the request sequence without sending. No live upload has been performed. The protocol
and the signature format are confirmed from the **VRChat SDK's own source** (`com.vrchat.base`
3.10.7: `Editor/.../API/VRCApi.cs`, `Runtime/.../Scripts/ApiFileHelper.cs`, and the bundled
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

## 2. File upload flow

For an avatar, upload the bundle as a file, then its rsync signature.

1. `POST /file` `{ name, mimeType, extension }` → a File object with an `id` (`file_…`). Only when
   creating a **new** file; an existing avatar already has one (parse it from the avatar's
   `assetUrl`, `…/file/{fileId}/{version}/file`). `mimeType` is `application/x-avatar`
   (`GetMimeTypeFromExtension(".vrca")` in the SDK); `extension` is `.vrca`.
2. `POST /file/{fileId}` `{ signatureMd5, signatureSizeInBytes, fileMd5, fileSizeInBytes }` → a
   new version. `signature*` required; `file*` present for a full (non-delta) upload. All MD5s are
   **base64** of the raw digest bytes (`Convert.ToBase64String`), same as the S3 `Content-MD5`.
3. For `fileType` = `file`, then `signature`:
   - `PUT /file/{fileId}/{versionId}/{fileType}/start` → `{ url }`, a presigned AWS S3 URL
     (carries `AWSAccessKeyId`, `Expires`, `Signature`, `partNumber`, `uploadId`).
   - `PUT <url>` with the part bytes. The SDK sets `Content-Type` to the file's mime
     (`application/x-avatar` / `application/x-rsync-signature`) and `Content-MD5` to the raw MD5
     bytes (HttpContent serializes it base64). It reads the `ETag` from the response.
   - `PUT /file/{fileId}/{versionId}/{fileType}/finish`. A **simple** (single-part) upload sends
     **no body**; a **multipart** upload sends `{ etags: [...] }`. The SDK picks simple vs
     multipart by size, so the signature (small) finishes with no body and the bundle (large)
     with ETags.
4. Create or update the avatar record referencing the new file version. Out of scope here.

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

## 4. Open questions

- The multipart threshold and per-part mechanics for a very large bundle (the `partNumber` loop,
  resuming from an existing version's ETags). The simple single-part path is fully mapped.
- The avatar record create/update step (`VRCApi.CreateNewAvatar` / update, i.e.
  `POST /avatars` / `PUT /avatars/{id}`) is not documented here yet.
- No live upload has been performed, so the end-to-end round trip against the real API is
  unverified even though each component is.

## Implementation map

| piece | path |
|---|---|
| cookie jar parse | `crates/vrchat-api/src/cookies.rs` |
| client-derived headers + login | `crates/vrchat-api/src/lib.rs` |
| MD5 / MD4 / base64 | `crates/vrchat-api/src/digest.rs` |
| rsync signature | `crates/vrchat-api/src/signature.rs` |
| upload planner (no live send) | `crates/vrchat-api/src/upload.rs` |
