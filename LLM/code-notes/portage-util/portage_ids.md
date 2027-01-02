# crates/portage-util/src/portage_ids.rs
The one lookup of the `portage` user and group.

## module
- Portage `data.py`: `grp.getgrnam` / `pwd.getpwnam` by name (`PORTAGE_GRPNAME`, `PORTAGE_USERNAME`), never by number, and `userpriv_groups` from `getgrouplist`. The news reader used to parse `/etc/group` itself and missed NSS groups.
- `portuale-agent` keeps its own `getgrnam` for an arbitrary group spec.
