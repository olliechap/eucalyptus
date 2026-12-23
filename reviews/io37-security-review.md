# IO-37 security review

The review `reviews/io37-ruling.md` point 1 asks for: every route from a content source to a mounted package, and conditions C1 to C6. Reviewed at `68d76d6dc` (IO-37 is `2132afe0c`) by an agent that did not write it. "Test" means a test run for this review; "read" means the code was read and nothing was run. The browser routes were read only: no wasm build or browser ran.

## Result

C1 to C5 hold. C6 held in the engine's repository but not in a game's own; fixed in this change with a test. No route mounts a package past a failed check.

## Routes

All with a compiled-in key. Without one, content opens unverified, as before (ruled).

| Route | How it is checked | Evidence |
| --- | --- | --- |
| Native file | `Content::open_trusted`: tables read, then `Vfs::mount_verified`, before any block | test `trusted_content_opens_only_its_signed_package` |
| Folder | Refused; a folder has no signature | test `trusted_content_refuses_a_folder` |
| Bytes in memory | `pinned_memory` checks the pin and the signature; `open_trusted` checks the signature again | read |
| Ranged HTTP | `from_ranged` checks the pin and tables, then `mount_verified`, then `fetch_start` | test `a_trusted_ranged_package_fetches_nothing_before_its_signature_checks`; `web.rs` read |
| Whole HTTP, and a host that answers a range with 200 | Fetched whole, then as bytes in memory. The bytes arrive first, as ruled; none is used first | read |
| Variant package | The page picks a URL and its pin; same key and same route | read |
| Start set | A second reader over the same checked tables; each block is checked when it is read | read |
| Mod | `mount_mod`: only the ids in its allow-list, never by path | test `a_mod_shadows_a_verified_package_only_for_its_allowed_ids` |
| Agent tools (`io_*`, `asset_*`, `package_*`) | Each opens its own `Vfs` on a project's files; none can mount into a running game | read |

A client opens content in two places only: `client.rs` (888) and `web.rs` (631). Both take the trusted route when there is a key.

## Conditions

- **C1, signature first: holds.** See the table. Whole HTTP is the ruled exception for fetching.
- **C2, the parsed tables are what is checked: holds.** The signed prefix comes from the reader's own header and tables. A ranged reader's tables cannot change after parsing: `deliver` fills data chunks only.
- **C3, no fallback: holds.** `with_content` ends in the page's failure and `Client::new` returns the error. A 200 answer changes how bytes arrive, not whether they are checked.
- **C4, only a missing key turns checking off: holds.** A malformed `EUC_CONTENT_KEY` fails the build, and one that is not a valid key is an error at load. No setting, page value or runtime environment variable is read. `io.verify_blocks` off does not stop a signed package's block checks.
- **C5, trust set only by `Vfs`: holds.** `Trust` is private and set by the mount methods. Test: `a_mounts_own_kind_is_no_claim_to_trust`.
- **C6, the secret key: holds after a fix.** `euc-package` alone reads a release key, and prints only public halves. See finding 1.

## Attacks

- **Shadowing by id or path:** an unverified mount at any priority may add what a verified package lacks, and never answers for what it holds. Tests: `an_unverified_mount_never_shadows_a_verified_package`, `a_verified_patch_shadows_a_verified_base`.
- **Cache:** cleared under the mounts' write lock and filled under the read lock, so no read from before a mount lands after it (read).
- **Mod exception:** a mod cannot answer by path, nor for an id outside its list.
- **Key scan:** needs the whole prefix and 64 lowercase hex digits; a prefix alone, capitals, an invalid point and trailing text are tested.
- **Web packing:** a keyed module with unsigned or wrongly signed content is refused at pack time.

## Findings

1. **Low, fixed.** In a game's own repository, with no engine above and no `--project`, `keygen` and `content-key` had no project to compare with, so they wrote and read a secret key inside it. The nearest folder with `.git` is now the project. Test: `a_games_repository_keeps_its_secret_keys_out`.
2. **Low, fixed under PKG-07.** The inside-project check these commands share passed a path through a link, a missing folder and `..`, and passed every key when `--project` did not exist. `keygen --engine` with a missing folder did the same and is fixed here.
3. **Low, not fixed.** A keyed desktop pack is accepted when some `.mpak` is present but not `content.mpak`; the game then refuses to start. It fails closed, and the ruling asks for any `.mpak`.
4. **Low, not fixed, older than IO-37.** A mod's mount does not pass on `asset_levels`, so a mod's asset with several levels loads only its first.
5. **Note, ruled.** Packing without `--shipping` allows a game with no key. A `.mreg` beside a package is matched by build id, not signed (IO-40).

## Not checked

A real browser or host, a wasm build, and the release key's handling, which is a person's job.
