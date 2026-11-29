# crates/sestante/src/applets/eixdb.rs
Reader and writer of the eix index file, format version 39 (eix 0.36.9), written from `doc/eix-db.txt` of the eix tarball and checked against real files.

## fn read
Reads the whole file and rejects any other format version, bad magic or trailing bytes. Checked on the host's `/var/cache/eix/portage.eix` (19510 packages): it reads, every version string rebuilt from its parts splits back to the same parts, and `write(read(x))` reads back equal (unit test `the_host_database_reads_when_present`, skipped when the file is absent). The per-package "offset to next package" number is read and ignored.

## fn write
Hash tables are filled in order of first use, so the bytes differ from eix's own file (eix sorts differently) but eix reads the result: `eix --xml` over a database written here is identical, line for line, to the one over a database written by `eix-update` on the same tree (19463 packages). The header saves dependencies, REQUIRED_USE and SRC_URI (bits 0x07). World sets are not written (empty vector).

## fn put_number
The number encoding is described in the format file; the examples there are the unit test. A number whose first byte is 0xFF is written with one marker byte more and a 0x00 for that byte.

## fn split_version
Splits `1.2c_pre12_alpha-r01.01-foo` into typed parts (first, primary, char, suffixes, revision, inter-revision, garbage) as the format file describes. Equal to eix's own split on every version of the host database.
