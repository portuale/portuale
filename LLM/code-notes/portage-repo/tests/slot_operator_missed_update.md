# crates/portage-repo/src/tests/slot_operator_missed_update.rs
The missed OpenSSL slot-operator update (Portage 3.0.84, bug 984929).

## fn or_choice_does_not_block_the_slot_operator_update
- Portage 3.0.84 `lib/portage/tests/resolver/test_slot_operator_missed_update.py::testBacktrackMissedOpenSSLUpdateTestCase` translated to the hermetic resolver: installed `app-misc/p984foo` records `dev-libs/p984prov:0/3=`, installed `x11-drivers/p984drv` records `|| ( dev-libs/p984compat:3 dev-libs/p984prov:0/3 )`; `--update --deep` with `p984drv` as the world seed merges `p984prov-4.1.0`, `p984compat-3.6.5` and `p984foo-1.0.0`. Red before the `_atom_has_any_of_alternative` port (the merge list was empty).
- Uses unique `p984*` names so the host's global repos.conf cannot shadow the temporary repo.

## fn missing_any_of_alternative_keeps_openssl_at_its_old_slot
- Upstream `testBacktrackAnyOfAlternativeUnavailableTestCase`: with no `p984compat` ebuild, `--update --deep` still plans nothing; the allowed-through candidate is masked by normal backtracking rather than the probe's veto.
