# Mod catalog API contract

The launcher calls Modrinth directly and uses `api.stserver.ru` as the only
CurseForge gateway. No CurseForge API key is embedded in the launcher.

## CurseForge gateway

The launcher currently expects these CurseForge-compatible routes under
`https://api.stserver.ru/v1`:

- `GET /mods/search` — CurseForge Search Mods response (`{ "data": [...] }`).
  Query parameters include `gameId=432`, `classId`, `searchFilter`,
  `gameVersion`, `modLoaderType`, `pageSize`, `index`, `sortField`, and
  `sortOrder`. The launcher only sends `modLoaderType` when `gameVersion` is
  also present, as required by the CurseForge API. The initial Minecraft mod
  search uses `classId=6`, `pageSize=40`, `index=0`, `sortField=2`, and
  `sortOrder=desc`; these are valid values in the official API (the maximum
  page size is 50). The gateway must forward the query parameters and add its
  server-side `x-api-key` when calling CurseForge.

  Non-2xx response bodies from this route are surfaced in the launcher error
  message (up to 1,200 characters) so gateway/upstream validation details are
  visible instead of only a generic HTTP status.
- `GET /mods/{modId}` — project metadata including summary, screenshots, icon,
  authors, and official website link.
- `POST /fingerprints/{gameId}` — optional CurseForge fingerprint matching
  route. The launcher uses `gameId=432` and sends `{ "fingerprints": [number] }`;
  the gateway should forward it to CurseForge's official `POST /v1/fingerprints/{gameId}`
  endpoint using its server-side API key. If this route is not available, the
  launcher falls back to exact project-name search.
- `GET /mods/{modId}/description` — full HTML description response
  (`{ "data": "..." }`). The official CurseForge API exposes this separately
  from project metadata; the backend must add the server-side API key.
- `GET /mods/{modId}/files` — CurseForge Get Mod Files response
  (`{ "data": [...] }`). It accepts `gameVersion`, `modLoaderType`,
  `pageSize`, and `index`. The versions screen queries the supported loader
  types separately (including `Any`) and merges responses by file ID because
  the official File response does not carry a per-file mod-loader field. It
  paginates up to the API's 10,000-result limit per loader query.
- `GET /mods/{modId}/files/{fileId}/download` — **launcher download proxy**.
  This route must stream the selected file bytes from CurseForge to the client,
  forwarding any required API-key/CDN authentication on the server. It should
  return the file body (not JSON containing a CDN URL), and should preserve the
  upstream content length when available.

The search and versions payloads use the normal CurseForge v1 response shape.
The parser also accepts a top-level array and a `{ "results": [...] }` search
wrapper. Fields used by the launcher include project `id`, `name`, `summary`,
`authors`, `logo.url`, `screenshots`, `links.websiteUrl`, `downloadCount`, and
file `id`, `fileName`, `displayName`, `fileDate`, `fileLength`, `gameVersions`,
and `hashes`.

## Modrinth

The launcher uses the public Modrinth API v2. Search facets filter project
type, Minecraft version, loader category, and environment; versions are then
filtered again for the selected instance:

- `GET https://api.modrinth.com/v2/search`
- `GET https://api.modrinth.com/v2/project/{projectId}` — title, summary,
  Markdown body, official URL, and screenshot gallery.
- `GET https://api.modrinth.com/v2/project/{projectId}/version`

Mod downloads use the primary file URL returned by the Modrinth version API.

## Security and validation

- CurseForge search, version lookups, and file bytes stay behind the server
  gateway. The launcher never sends an `x-api-key` header.
- All file downloads must use HTTPS and a trusted provider host.
- Mod filenames are restricted to a single `.jar` filename; path traversal is
  rejected.
- The selected Minecraft version and mod loader are checked before install.
- Automatic install filters versions for the selected instance's exact Minecraft
  version and loader, including CurseForge's universal `Any` files, and prefers
  a stable Release before Beta or Alpha. Within the chosen channel, the newest
  update timestamp wins.
- Downloads go through the launcher's shared downloader, which writes atomically
  and verifies SHA-1 and file size when supplied by the provider.
