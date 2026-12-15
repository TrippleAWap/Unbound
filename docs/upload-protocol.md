# VRChat avatar upload protocol

How a built avatar bundle (`.vrca`) is pushed to VRChat (PLAN §6 D1, Phase 7). This covers
authentication and the file API; building the bundle itself is Phase 5, and creating/updating the
avatar record (so its `assetUrl` points at the new file version) is the caller's job.

Status: **login is implemented and verified live**; the upload flow below is implemented as a
**dry-run planner only** (`crates/vrchat-api/src/upload.rs::plan`) that computes every value and
lays out the request sequence without sending. No live upload has been performed. Items that a
live capture still needs to confirm are marked `[uncertain]`.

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
   `[uncertain: closest value in the API enum, not explicitly tied to .vrca]`; `extension` is
   `.vrca`.
2. `POST /file/{fileId}` `{ signatureMd5, signatureSizeInBytes, fileMd5, fileSizeInBytes }` → a
   new version. `signature*` required, `file*` optional. All MD5s are **base64**, not hex (the
   reference's `"…=="` examples; same encoding as the S3 `Content-MD5`).
3. For `fileType` = `file`, then `signature`:
   - `PUT /file/{fileId}/{versionId}/{fileType}/start` → `{ url }`, a presigned AWS S3 URL
     (carries `AWSAccessKeyId`, `Expires`, `Signature`, `partNumber`, `uploadId`). `partNumber`
     query param is deprecated; the first part starts by default.
   - `PUT <url>` with the part bytes. `Content-MD5: base64(md5(bytes))` and
     `Content-Type` = the file's mime (`application/x-avatar` / `application/x-rsync-signature`)
     `[uncertain: the reference documents no S3 request headers]`. The response `ETag` feeds
     finish.
   - `PUT /file/{fileId}/{versionId}/{fileType}/finish`
     `{ etags: [...], maxParts: "0", nextPartNumber: "0" }`. **Omit `etags` for the
     `signature`.** `maxParts`/`nextPartNumber` are deprecated and always `"0"`.
4. Create or update the avatar record referencing the new file version. Out of scope here.

`versionId` is an integer ≥ 1. `fileType` ∈ `file | signature | delta` (we use `file` and
`signature`; delta is for incremental re-uploads and is not used for a first upload).

## 3. The rsync signature

VRChat uploads a librsync signature of the bundle so later versions can be deltas. Format
(`crates/vrchat-api/src/signature.rs`), big-endian:

```text
u32  magic            0x72730136 = RS_MD4_SIG_MAGIC   [uncertain: may be BLAKE2 0x72730137]
u32  block_len        2048
u32  strong_sum_len   16 (full MD4)
per block (file split into block_len chunks; last may be shorter):
  u32            weak_sum     rolling checksum, big-endian
  u8[strong_len] strong_sum   MD4(block)[..strong_len]
```

Weak sum (librsync, `RS_CHAR_OFFSET` = 31): `s1 = Σ (byteᵢ + 31)`, `s2 = Σ s1ᵢ`, both mod 2¹⁶,
`weak = (s2 << 16) | s1`.

MD4 and the weak-sum recurrence are unit-tested (RFC 1320 vectors; a hand-computed rollsum). The
strong-sum **algorithm choice** is the open question: modern librsync defaults to BLAKE2, older to
MD4, and the VRChat client embeds both. Confirm against a captured signature; switching to BLAKE2
is only a different `magic` and strong-sum function — the framing is identical.

## 4. Open questions

- [uncertain] Strong sum: MD4 (`0x72730136`) vs BLAKE2 (`0x72730137`), and the `strong_sum_len`
  VRChat uses. Needs a captured `.sig`.
- [uncertain] S3 PUT headers: whether `Content-MD5` (base64) is required and the exact
  `Content-Type` the presigned URL was signed with.
- [uncertain] `POST /file` `mimeType`/`name` for an avatar bundle (observed enum value vs. what
  the SDK sends).
- The avatar record create/update step (`POST /avatars` / `PUT /avatars/{id}`) is not documented
  here yet.

## Implementation map

| piece | path |
|---|---|
| cookie jar parse | `crates/vrchat-api/src/cookies.rs` |
| client-derived headers + login | `crates/vrchat-api/src/lib.rs` |
| MD5 / MD4 / base64 | `crates/vrchat-api/src/digest.rs` |
| rsync signature | `crates/vrchat-api/src/signature.rs` |
| upload planner (no live send) | `crates/vrchat-api/src/upload.rs` |
