# 0122. Keep the record of the radio start in one file

- Status: Accepted
- Date: 2026-12-30
- Source: Recorded ([platforms#938](https://github.com/xila-project/platforms/issues/938))
- Crates: `xila-drivers-espressif`
- Review trigger: the first creation of an entry after a mount writes no more to the root directory of the volume, or another step of the start writes to the storage. Checked on 2026-12-31: Core now limits the growth of each log at the mount (Core decision 0477), and the record causes 14 erases in 100 starts. The decision stays.

## Context

[Decision 0101](0101-retry-an-interrupted-wifi-startup-one-time.md) records an
interrupted radio start with two markers. Each marker was a directory in
`/configuration/system`. Each start of the board made one directory and removed
it.

LittleFS adds each metadata change to the log of a directory. It compacts the
log only when the block of 4,096 bytes is full. A path lookup reads the log of
each directory on the path. One start of the board added:

- 32 bytes to the log of the root directory. The first new entry after a mount
  reserves a group of inodes there
  ([record 0439 of Core](https://github.com/xila-project/core/blob/main/documentation/decisions/0439-give-each-little-fs-entry-a-persistent-inode.md)).
  Each path lookup reads this log.
- 224 bytes to the log of `/configuration/system`, where the start reads many
  files.

Thus each start was slower than the one before, until LittleFS compacted the
root directory after 87 to 108 starts.

## Decision

One file, `/data/system/wifi_start`, holds the state as one byte: the last start
returned, the last start did not return, or its automatic retry did not return.
The firmware writes the file before and after each radio start, and never removes
it. The rules of decision 0101 stay. This record replaces its two markers.

The file is not in `/configuration/system`, because few steps of the start
read `/data/system`.

## Impact on the design priorities

Computer test with the storage image of the WT32-SC01 Plus of 30 December 2026
and 500 starts. The table gives the numbers for one start.

| | Two markers | One file |
|---|---|---|
| Read operations, lowest | 16,295 | 24,456 |
| Read operations, mean | 77,722 | 25,190 |
| Read operations, highest | 149,545 | 28,076 |
| Bytes written | 332 | 164 |
| Blocks erased | 1.07 | 0.04 |

The lowest value of the two markers comes after LittleFS compacted the root
directory. With one file, the root directory of the image stays as it is,
because nothing writes to it.

## Alternatives that were rejected

- One file in `/configuration/system`. The mean is 26,876 read operations, and
  the highest value is 32,988.
- RTC memory. A power cut clears it (decision 0101).
- A compaction of the volume at each start. It reads each directory of the
  volume, and the log becomes longer again between two compactions.

## Consequences

- A marker directory of an earlier firmware stays in `/configuration/system`
  when a start was interrupted directly before the update. The firmware does not
  read it. It keeps two blocks (8 KiB), and the factory reset does not remove
  it.
- Another program that makes a file or a directory at each start brings the same
  fault back. It must keep one file and change its contents.
