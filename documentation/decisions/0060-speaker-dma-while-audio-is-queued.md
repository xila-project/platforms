# 0060. Run the speaker DMA only while a stream has queued audio

- Status: Accepted (supersedes 0051)
- Date: 2026-12-14
- Source: Recorded (https://github.com/xila-project/applications/issues/509)
- Crates: `xila-drivers-espressif`
- Review trigger: hardware measurements show an unacceptable latency for the first sound after a pause, or audible clicks when the output starts and stops between sounds

## Context

Record 0051 (2026-12-08, [platforms#395](https://github.com/xila-project/platforms/issues/395)) reserved the DMA storage on the
first open of a playback stream. It freed the storage after the last stream
closed and playback drained. While a stream was open, the output task kept the
I2S DMA running. It mixed one 256-frame block for each descriptor, about 190
blocks each second, also when every stream queue was empty.

Serpent and Synth keep a stream open while their window exists. On the
WT32-SC01 Plus, this idle mixing took 12% to 15% of the processor for the
whole life of such a window. The measurements of 14 December 2026 are in
applications#509.

## Decision

Run the DMA only while a started stream has queued frames, or while a closed
stream still drains. A write, a start or a flush that leaves a started stream
with queued frames starts the output task when it is stopped, and reserves the
DMA storage. A prefill write to a paused stream, a start of an empty stream and
a flush of an empty or paused stream reserve nothing. When no started stream has queued
frames, the task sends the drain blocks of silence. Then it stops the DMA and
frees the storage, also when streams stay open. Core reports the queued
frames with `AudioSystem::has_queued_frames`.

The task makes its last check for queued frames under the activity lock. The
device starts the output under the same lock, after the write or the start.
Thus a write that adds frames while the task stops starts the task again.

A closed stream waits in the closing list only while the output task runs,
because only that task releases the closing streams. When the task is stopped,
the close releases the mixer slot at once. A failed start puts the stream back
in pause.

## Impact on the design priorities

RAM: no change in static RAM. The 8,288 bytes of DMA storage on the internal
heap are reserved only while audio plays, not while a stream is open.

Flash memory: 452 more bytes of `.text` on the WT32-SC01 Plus, measured
against `main` with the same lockfile.

CPU time: an open stream that plays nothing uses no processor time. With
Serpent open, the processor load went from 21.5% to 3.7%. A start of an empty
stream also starts no DMA.

Security and stability: the task stops the DMA before it frees the storage.
The driver now reserves the 8,288 bytes of DMA storage on the internal heap
again after each pause, not once for each open. When the internal heap is
full, this reservation can fail during a session, for example in Synth
between two notes. The write, the start or the flush then returns
`OutOfMemory` (a write that queued frames returns its progress), and Synth
switches to its silent mode until the user selects "Retry audio".

## Alternatives that were rejected

- Keep the DMA running while a stream is open (record 0051). This uses 12% to
  15% of the processor for each idle open stream.
- Let each application close the playback device when it is silent. Each
  application must then repeat this logic, and each sound pays for an open and
  a DMA reservation.
- Stop the DMA after silent mixed blocks. A stream can queue silence, and a
  stream at volume 0 mixes silence. The output then stops with frames still
  queued, and a writer or a flush waits for ever.

## Consequences

The out-of-memory error of the DMA reservation moves from the open to the
first write, start or flush that needs the output. A write that queued frames
still reports its progress. The next write, start or flush tries the
reservation again.

The first sound after a pause waits for the start of the DMA. This latency is
not measured.

## References

- https://github.com/xila-project/applications/issues/509
- https://github.com/xila-project/core/pull/1244
- 0051. Allocate speaker DMA on demand (superseded by 0060; see the index)
