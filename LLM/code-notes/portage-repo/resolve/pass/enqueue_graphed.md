# crates/portage-repo/src/resolve/pass/enqueue_graphed.rs
Read a graphed entry's metadata and enqueue its dependencies.

## fn enqueue_graphed_entry
- Backlog #1070 bug A (2026-12-20): a binary's metadata is read for the chosen build, `BinaryBuild::of(resolved)` (`BUILD_ID` and `BUILD_TIME`). It used to pass the `BUILD_ID` alone, so a local `$PKGDIR` build with the same version and id as the chosen binhost build shadowed it: on the host, `dev-libs/libfido2-1.17.0` local build 2 (`openssl:0/3=`) was walked instead of the chosen binhost build 2 (`openssl:0/4=`) and pulled `[ebuild rS] dev-libs/openssl-3.6.5` into a slot conflict with openssl 4. Portage walks the chosen package object's own metadata. Contract pin: pmtest `test_1070a_same_build_id_reads_the_chosen_instance.py`.
