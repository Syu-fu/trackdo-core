# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.10.0] - 2026-12-02

### Added

- Skipping an occurrence in advance with `Replica::skip_occurrence_on`,
  such as a weekday off. Completing, skipping and resuming pass over
  occurrences already done or skipped. On the date the task is due it skips
  now, and an earlier date resolves a missed occurrence. Only rules counted
  from the due date have occurrences known in advance
  (`CommandError::CountedFromCompletion`), and the date must be one the rule
  names (`CommandError::NotAnOccurrence`).
- Undoing a skip with `Replica::unskip_occurrence`. The due date stays as
  it is. Only a skipped occurrence can be unskipped
  (`CommandError::NotSkipped`).
- `Recurrence::next_due_except` and `Recurrence::is_occurrence`.

### Changed (Breaking)

- `OccurrenceChange::Resolution` holds an `Option<Resolution>`, and on the
  wire its `value` may be `null`, which undoes the resolution.
- `PROTOCOL_VERSION` is 10.

## [0.9.0] - 2026-11-30

### Added

- Skipping occurrences of repeating tasks with `Replica::skip_occurrence`.
  It moves on to the next occurrence as completing does, stopping the
  timer, reopening the tasks below and starting a new occurrence. A paused
  task cannot be skipped (`CommandError::Paused`).
- `Occurrence`, the record of one occurrence of a repeating task, keyed by
  the task and the date it was due on and holding its `Resolution`: the
  `Outcome` (done or skipped) and when it was decided. Completing or
  skipping a repeating task records the occurrence it was due on, or
  today's when it has no due date. Devices dealing with the same
  occurrence concurrently write to the same record, so it is counted once.
- `Replica::occurrence_counts` counts the occurrences of a task done and
  skipped, `missed_occurrences` lists the dates of its rule passed over
  without a record, and `occurrence` and `occurrences` read the records.
- Stored states written by earlier versions, which lack occurrences, still
  load.

### Changed

- **Breaking:** `OpTarget` has the `Occurrence` variant, and `Snapshot` and
  `ReplicaState` an `occurrences` field.
- **Breaking:** `PROTOCOL_VERSION` is 9. Operations may now record
  occurrences, and snapshots carry `occurrences`.

## [0.8.0] - 2026-11-29

### Added

- Pausing repeating tasks with `Replica::pause_recurrence` and resuming them
  with `resume_recurrence`. A paused task, told by `Task::is_paused`, loses
  its due date and schedule and cannot be completed
  (`CommandError::Paused`). Resuming starts a new occurrence: the task
  becomes due on the date it would next be due if done today, skipping the
  occurrences missed while paused. Changing the rule of a paused task keeps
  it paused; stopping it repeating unpauses it.
- Folders, created with `Replica::create_folder` and edited with
  `rename_folder`, `set_folder_color`, `move_folder` and `delete_folder`. A
  `Folder` has a name, a color from the tag palette and a `Position`, and
  its id derives from its name as a tag's does. `folders_in_order` lists the
  folders that are not deleted by position.
- Filing tasks in folders with `Replica::set_folder`. Only top-level tasks
  are filed (`CommandError::NotTopLevel`); the tasks below them follow.
  `folder_of` and `tasks_in_folder` give the folder each task is listed in.
  Tasks of a deleted folder are listed in no folder until it is restored.
- `Position`, a fractional index, so an item of a list is moved by writing
  only its own position.
- Stored states written by earlier versions, which lack folders, paused
  flags and task folders, still load.

### Changed

- **Breaking:** `TaskChange` has the `Paused` and `Folder` variants,
  `TaskRegisters` the `paused` and `folder` fields, `OpTarget` the `Folder`
  variant, and `Snapshot` and `ReplicaState` a `folders` field.
- **Breaking:** `IdGen` requires `folder_id`, for a folder whose
  name-derived id is taken.
- **Breaking:** `PROTOCOL_VERSION` is 8. Operations may now pause tasks,
  file them in folders and write folders, and snapshots carry `folders`.

## [0.7.0] - 2026-11-24

### Added

- Time estimates, set and cleared with `Replica::set_estimate`. An
  `Estimate` is a whole number of minutes, from one to 60,000, and is read
  with `Task::estimate`, to compare with the time spent on the task.
- `Replica::occurrence_total`, the time spent on a repeating task since its
  current occurrence began, apart from earlier occurrences. Completing a
  repeating task records when the next occurrence began, read with
  `Task::occurrence_start`. For a task never completed while repeating, it
  equals `task_total`.
- `TimeEntryView::duration_since`, the measured time after a given instant.
- Stored states written by earlier versions, whose tasks lack an estimate
  or an occurrence start, still load.

### Changed

- **Breaking:** `TaskChange` has the `Estimate` and `OccurrenceStart`
  variants, and `TaskRegisters` the `estimate` and `occurrence_start`
  fields.
- **Breaking:** `PROTOCOL_VERSION` is 7, as operations may now carry
  estimates and occurrence starts that older clients cannot decode.

## [0.6.0] - 2026-11-03

### Added

- Recurring tasks, set with `Replica::set_recurrence` and stopped with
  `clear_recurrence`. A `Recurrence` holds an RFC 5545 recurrence rule, its
  first occurrence and a `RecurrenceBasis`: `Due` follows the rule's own
  dates, while `Completion` counts from the day the task is done. The first
  occurrence is the task's due date; a task without one becomes due today.
- Completing a recurring task with `Replica::complete` keeps it to do and
  moves its due date to the next occurrence: the first one after the due
  date that is not past, or the one after today when counted from
  completion. It also unschedules the task and reopens the completed tasks
  below it. Once the rule has ended, the task is completed as usual.
- `rrule::RRule`, a recurrence rule of whole days parsed from text such as
  `FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1`. It supports `FREQ`
  (`DAILY` to `YEARLY`), `INTERVAL`, `COUNT`, `UNTIL` (a date), `BYMONTH`,
  `BYWEEKNO`, `BYYEARDAY`, `BYMONTHDAY`, `BYDAY`, `BYSETPOS` and `WKST`, and
  rejects parts finer than a day. `RRule::occurrences` lists its dates,
  counting the start as the first, as RFC 5545 does. The dates are checked
  against python-dateutil.
- `Date::weekday`, `add_days`, `days_until`, `ordinal`, `days_in_month`,
  `days_in_year` and `from_unix_days`, and the `Weekday` type.
- Stored states written by earlier versions, whose tasks lack a recurrence,
  still load.

### Changed

- **Breaking:** `Clock` has a `today` method returning the device's local
  date, which only the host knows the time zone of.
- **Breaking:** `TaskChange` has a `Recurrence` variant, `TaskRegisters` a
  `recurrence` field, and `CommandError` the `RRule` and `Recurrence`
  variants.
- **Breaking:** `PROTOCOL_VERSION` is 6, as operations may now carry
  recurrences that older clients cannot decode.

## [0.5.0] - 2026-11-01

### Added

- Tag color, set with `Replica::set_tag_color`: one of the eight
  `TagColor`s of a fixed palette (`red`, `orange`, `yellow`, `green`,
  `blue`, `purple`, `pink`, `gray`) or none. Clients pick the shade, so a
  tag can suit both light and dark themes.
- Stored states written by earlier versions, whose tags lack a color, still
  load.

### Changed

- **Breaking:** `TagChange` has a `Color` variant and `TagRegisters` a
  `color` field.
- **Breaking:** `PROTOCOL_VERSION` is 5, as operations may now carry tag
  colors that older clients cannot decode.

## [0.4.0] - 2026-10-25

### Added

- Task priority (`none`, `low`, `medium`, `high`), set with
  `Replica::set_priority`.
- Task note, set with `Replica::set_note`: multi-line text of up to 10,000
  characters, where concurrent edits keep the newest one as a whole. Line
  breaks are normalized to `\n` and trailing whitespace is dropped; an empty
  note removes it.
- Task due date, set with `Replica::set_due`: a `Date` without a time zone,
  sent as `YYYY-MM-DD`, so it names the same day wherever the device is.
- Task scheduled time, set with `Replica::schedule`: an instant in Unix
  milliseconds like time entry times, shown in each device's time zone.
- Subtasks: a task names its parent as another register, and
  `hierarchy::Hierarchy` derives the tree every replica shows. A parent that
  has not arrived yet is ignored, and so is the parent written last in each
  cycle that offline moves create. A task counts as deleted when any
  ancestor is deleted, and is restored with it. `Replica::set_parent` moves
  a task and refuses moves that would create a cycle
  (`CommandError::Cycle`), and `Replica::hierarchy` returns the tree.
- Tags, a new kind of entity with a name and a tombstone, managed with
  `Replica::create_tag`, `rename_tag` and `delete_tag`. A new tag's id is a
  UUIDv5 of its name (`TagId::for_name`), so devices creating the same tag
  offline end up with one; a name whose id a renamed or deleted tag holds
  gets a fresh id. Creating a tag that exists returns it, and renaming to a
  name in use fails with `CommandError::TagNameTaken`. Names are compared
  exactly and are at most 50 characters.
- Tagging tasks with `Replica::tag_task` and `untag_task`. Each tag on a
  task is a register of its own, so tags added on different devices are all
  kept. `Replica::tags_of` and `tasks_tagged` leave out deleted tags and
  tags not received yet.
- Stored states written by earlier versions, which lack the new task
  fields and tags, still load.

### Changed

- Deleting a task also stops running timers below it, and timers below a
  task deleted elsewhere are derived to stop when it was deleted. Tasks
  below a deleted task cannot be edited, and their time is not tracked.
- **Breaking:** `IdGen` has a `tag_id` method, and `Snapshot`,
  `ReplicaState`, `OpTarget` and their DTOs carry tags. Snapshots on the
  wire must include `tags`.
- **Breaking:** `PROTOCOL_VERSION` is 4, as operations may now carry task
  fields that older clients cannot decode.
- **Breaking:** `Task::from_registers` takes a `TaskRegisters`, and
  `Task::registers` replaces the `*_register` accessors, so adding a task
  field no longer changes every caller.

## [0.3.1] - 2026-10-18

### Added

- `trackdo_protocol::state::ReplicaStateDto`, a JSON form of `ReplicaState`
  for hosts to persist between launches. Loading it validates the data the
  same way as data from the server. It does not go over the wire, so
  `PROTOCOL_VERSION` is unchanged.

## [0.3.0] - 2026-10-18

### Added

- `Replica::reject` drops pending operations the server refused for good, so
  one invalid operation no longer blocks every later push. The rejected
  writes stay applied locally until a newer write to the same field arrives.
- `LogId` identifies a server operation log. Replicas learn it from
  snapshots and expose it as `Replica::log_id`; a snapshot of another log,
  e.g. after the server was restored from a backup, replaces `last_seq`
  instead of only moving it forward. Writes that snapshot lacks are queued
  again with their original timestamps, so writes the old log took with it
  reach the server again without overriding anything written after them.
- `trackdo_protocol::event::EventId`, the SSE event id `<log_id>:<seq>` that
  clients send back as `Last-Event-ID`, so the server can refuse to resume
  from a position in a log it no longer has.

### Changed

- **Breaking:** `Snapshot` and `ReplicaState` carry a `log_id`, and
  `Snapshot` no longer implements `Default`.
- **Breaking:** snapshots on the wire carry `"log_id"`, and
  `PROTOCOL_VERSION` is 3.
- **Breaking:** `ProtocolError` has a new `InvalidEventId` variant.

## [0.2.0] - 2026-10-18

### Added

- `TimeEntry` with independent `started_at`, `stopped_at` and `deleted`
  registers, plus `duration` and `needs_attention` for entries whose stop
  time precedes their start time after concurrent edits.
- Time tracking commands on `Replica`: `start`, `stop`, `edit_times`,
  `delete_entry` and `add_entry`. Starting a timer stops the running one,
  times may not lie in the future, and an entry never stops before it starts.
- Completing or deleting a task stops its running timer, and starting a timer
  on a done task reopens it.
- Read API for time tracking: `running_entry`, `is_in_progress`,
  `entries_for`, `tracked_entries` and `task_total`, returning
  `TimeEntryView`s. When syncing leaves several timers running, the one
  started last wins and the others are shown as stopped when it started; a
  timer running on a deleted task is shown as stopped when the task was
  deleted.
- Replicas write such derived stops back as operations after applying remote
  operations or snapshots, so stored state catches up with what is shown.
- Time entry operations on the wire:
  `"target": { "type": "time_entry", "entry_id", "task_id", "change" }`.
- Snapshots carry time entries, both in core (`Snapshot::time_entries`) and
  on the wire (`"time_entries"`, with every field's register). `TimeEntry`
  exposes its registers and can be rebuilt with `from_registers`.

### Changed

- **Breaking:** `Op` now carries an `OpTarget` naming the entity it writes to,
  so operations can address entities other than tasks. `FieldChange` is
  renamed to `TaskChange`.
- **Breaking:** wire format of operations nests the task id and change under
  `"target": { "type": "task", ... }`. `PROTOCOL_VERSION` is now 2.
- **Breaking:** `IdGen` requires `time_entry_id`, and `ReplicaState` gains
  `time_entries`.
- **Breaking:** `Replica::apply_snapshot` takes a `Snapshot`, and rejects one
  that moves a known time entry to another task. `SnapshotDto::new` and
  `into_core` are replaced by `From<&Snapshot>` and `TryFrom<SnapshotDto>`, and
  the wire snapshot requires `"time_entries"`.

## [0.1.0] - 2026-10-17

### Added

- `trackdo-core`
  - Hybrid Logical Clock (`Hlc`) with total ordering and overflow detection.
  - Last-writer-wins register (`Lww`) whose merge is a semilattice join.
  - `Task` aggregate with independent `title`, `status` and `deleted` registers,
    field-wise merge and deletion as a tombstone.
  - Validated `Title` (trimmed, single line, 1–500 characters).
  - `Replica` with `create` / `rename` / `complete` / `reopen` / `delete`
    commands, remote operation delivery, acknowledgement, snapshots and
    state export/restore.
  - `Clock` and `IdGen` traits so hosts inject time and ids.
- `trackdo-protocol`
  - JSON wire format for operations and snapshots, with validation on decode.
  - `PROTOCOL_VERSION` = 1.

[Unreleased]: https://github.com/Syu-fu/trackdo-core/compare/v0.10.0...HEAD
[0.10.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/Syu-fu/trackdo-core/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Syu-fu/trackdo-core/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Syu-fu/trackdo-core/releases/tag/v0.1.0
