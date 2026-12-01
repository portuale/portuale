S0.4 seam notes (read of fetch_sources.rs / fetch.rs, 2026-12-01)
- fetch_sources(FetchSourcesArgs) reads SRC_URI through repo_aux_metadata and calls fetch_src_uri with FetchOptions { use_flags, ... }.
- all_uri seam: FetchOptions has no all-URI switch (only list_src_uri has); add FetchOptions.all_uri used by the flatten predicate.
- no-digest seam: fetch_src_uri refuses a file without a Manifest entry; add FetchOptions.verify_digests (default true).
- S0.3 (emerge -F --fetch-all-uri on both sides) was NOT run in this pass; residue #942 stays unconfirmed and unfiled.
