import http, { type BizResp, type Page } from './index.ts'

/** A wire entry that could not be determined automatically. */
export interface WirePending {
  unique_name: string
  prop: string
  raw: string
  /** candidate language keys; empty when nothing matched at all */
  candidates: string[]
  /** why it is pending (`no_match`, `ambiguous`, ...) */
  reason?: string
  /** marked "unclear": still listed, but sorted to the end */
  unclear: boolean
}

/** One `uniqueName@prop -> key` row of `wire.json`. */
export interface WireEntry {
  unique_name: string
  prop: string
  key: string
}

/** List pending wire entries (backend page is 0-based). */
export async function list_wire_pending(
  q: string,
  page: number,
  page_size: number,
  unclear?: boolean,
): Promise<BizResp<Page<WirePending>>> {
  const { data } = await http.get<BizResp<Page<WirePending>>>(
    '/v1/authed/raw_world_state/deps/wire/pending',
    { params: { q, page, page_size, unclear } },
  )
  return data
}

/** Resolve a pending entry by assigning a language key to (unique_name, prop). */
export async function resolve_wire(unique_name: string, prop: string, key: string) {
  await http.post('/v1/authed/raw_world_state/deps/wire/resolve', {
    unique_name,
    prop,
    key,
  })
}

/** Mark (or unmark) a pending entry as "unclear"; unclear entries sort last. */
export async function set_wire_unclear(unique_name: string, prop: string, unclear: boolean) {
  await http.post('/v1/authed/raw_world_state/deps/wire/unclear', {
    unique_name,
    prop,
    unclear,
  })
}

/** List the mappings already written in `wire.json`. */
export async function list_wire_entries(
  q: string,
  page: number,
  page_size: number,
): Promise<BizResp<Page<WireEntry>>> {
  const { data } = await http.get<BizResp<Page<WireEntry>>>(
    '/v1/authed/raw_world_state/deps/wire/entries',
    { params: { q, page, page_size } },
  )
  return data
}

/** Set (or overwrite) a mapping; also usable to resolve a pending entry. */
export async function set_wire_entry(unique_name: string, prop: string, key: string) {
  await http.post('/v1/authed/raw_world_state/deps/wire/entries', {
    unique_name,
    prop,
    key,
  })
}

/** Remove a mapping from `wire.json`. */
export async function delete_wire_entry(unique_name: string, prop: string) {
  await http.delete('/v1/authed/raw_world_state/deps/wire/entries', {
    params: { unique_name, prop },
  })
}
