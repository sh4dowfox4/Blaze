# Installed mod and shaderpack project matching

The instance Mods and Shaderpacks lists keep their local file rows immediately
visible, then resolve public project metadata asynchronously.

## Mods (`mods/*.jar`)

1. Compute the local JAR SHA-1 and ask Modrinth `GET /v2/version_file/{hash}?algorithm=sha1` for an exact file match, accepting only `project_type=mod`.
2. If the exact file is not on Modrinth, search Modrinth with the `project_type:mod` facet and accept an exact normalized project title/slug match.
3. If Modrinth has no exact match, ask the CurseForge gateway for an exact file fingerprint match (`POST /v1/fingerprints/432`) and verify Minecraft class ID `6` when returned by project details.
4. If the gateway does not expose fingerprint matching or returns no exact match, search CurseForge with `classId=6` and accept an exact normalized project title/slug match.

## Shaderpacks (`shaderpacks/*.zip`)

1. Compute the local ZIP SHA-1 and query Modrinth's exact version-file hash endpoint, accepting only `project_type=shader`.
2. If no exact Modrinth file match exists, search Modrinth with `project_type:shader` and require an exact normalized project title/slug match.
3. If Modrinth has no match, use the CurseForge fingerprint gateway and verify Minecraft class ID `6552` where available.
4. As a fallback, search CurseForge with `classId=6552`, requiring an exact normalized title/slug match.

A successful result supplies the provider project icon, title, author, installed release label, provider, project ID and canonical project URL. When a shaderpack is identified by project name rather than exact file hash, a trailing archive version such as `_r5.5.1` or `_v8.2.02` is retained from the local filename instead of showing a blank version. Clicking the matched shaderpack row opens the same in-launcher project page used for installed mods; the page loads the provider's Description and Versions tabs. Mod pages and shader pages use separate metadata and icon cache directories, so matching one content type cannot contaminate the other.

If neither provider returns a confident match, the launcher leaves the local filename-derived name, local version and stock icon in place. Temporary provider failures are not cached as "not found".

Metadata is surfaced as soon as provider lookup completes. Icon downloads run independently with a four-request limit so a slow image CDN does not delay titles, versions or authors. Icons are decoded and reduced to 96×96 PNG previews in blocking workers. Positive matches are cached for 30 days; negative matches for 7 days.
