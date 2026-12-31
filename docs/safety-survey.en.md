# TZreeWin protections – inventory

As of: 2026-12-31, version 0.16.1 (new name when copying and moving: A12, B18 to B20).

English version of `docs/safety-survey.md`. The German file is the source of
truth; both files must be kept in step (same ids, order, file references,
test names and test counts; `packaging/survey2html.py --check` compares them).

This list is the source for the section “Safety” of the project website
(English page `site/en/sicherheit.html`). It was produced by reviewing every
place that creates, changes, deletes or unpacks files or starts programs, and
`docs/behaviour-notes.md`. Every entry has been checked against the code.
Given are the location (`file:line`, paths from `crates/`) and the test that
demonstrates the protection, otherwise “no test”. Tests marked `(ignored)`
need real mount points and run only by hand in a user namespace (see
“Limits”).

What is not listed here is not protected. What is only partly protected is
listed under “Limits”.

## A. Prompts, confirmation and stale displays

**A1. Deleting only with an explicit Y** (Prune: with the typed word
“prune”, see E7). Enter alone does not confirm, N and Esc
cancel; the question names the path or the number and size of the tagged
files and says “This cannot be undone”.
Prevents: deleting by an accidental keystroke.
`tzw-core/src/app/fileops.rs:1352-1380`, `:1897-1931` –
Test: `delete_needs_a_confirmation`, `ctrl_delete_confirms_the_number_of_tagged_files`; that Enter alone does not confirm and the wording “This cannot be undone”: no test.

**A2. Ctrl-D asks for each file separately by default** (Y, N, A for all
remaining, Esc for none). Nothing is deleted before the last answer.
Prevents: deleting an overlooked tagged file along with the others.
`tzw-core/src/app/mod.rs:395`, `tzw-core/src/app/fileops.rs:2013-2066` –
Test: `ctrl_d_asks_for_each_file_by_default`, `yes_no_all_decide_which_files_are_deleted`, `esc_in_a_question_deletes_nothing`.

**A3. Commands for tagged files act only on displayed files.**
Tagged files hidden by the filter or by Ctrl-H are left untouched.
Prevents: deleting, moving etc. of files one cannot see.
`tzw-core/src/app/fileops.rs:961-982` –
Test: `ctrl_delete_never_includes_filter_hidden_tagged_files`, `commands_on_tagged_files_leave_hidden_ones_out`.

**A4. An open prompt belongs to exactly the display it came from.**
It remembers the structure state of the tree and the names of the files. If
the tree is read again in the meantime or a name changes, the command is
cancelled with “Directory list changed - operation cancelled”; this is
checked again at every confirming step.
Prevents: a confirmation acting on a different file than the one shown,
because the list has shifted underneath.
`tzw-core/src/app/fileops.rs:1047-1082`, `:1116-1136` –
Test: `stale_draft_is_refused_at_every_consuming_step`, `relog_during_delete_confirmation_cancels_via_install_log`, `a_relog_during_the_questions_cancels`, `a_graft_that_moves_an_approved_file_cancels_everything`.

**A5. When in doubt, the replace menu replaces nothing.** Enter means “no”:
existing targets remain, the files stay tagged and are counted as
conflicts.
Prevents: overwriting by a mere Enter.
`tzw-core/src/app/fileops.rs:1857-1875` – Test: `replace_menu_choices`.

**A6. A missing destination is created only after a prompt** (“Make new
path?”).
Prevents: copies into a mistyped, newly created folder.
`tzw-core/src/app/fileops.rs:1668-1672` –
Test: `missing_destination_asks_to_make_the_new_path`, `esc_at_make_path_and_file_exists_changes_nothing`.

**A7. Quitting only after a prompt; running operations are cancelled
cleanly.** Q or closing the window cancels an operation; the current file
is still completed or its partial copy removed, and only then does the
program end.
Prevents: half-written files caused by quitting.
`tzw-core/src/app/prompt.rs:509-515`, `tzw-ui/src/session.rs:671-695`, `:932-936`, `:1173-1186` –
Test: `q_quits_after_confirmation`, `quit_cancels_a_running_job`, `closing_the_window_during_an_operation_waits_for_it`.

**A8. While an operation runs, only Esc, Q and F1 are accepted.**
Prevents: new commands on a tree that is being changed.
`tzw-core/src/app/fileops.rs:944-954`, `tzw-ui/src/session.rs:1089-1098` (Esc), `tzw-core/src/app/mod.rs:959-970` (F1 only opens the manual) –
Test: `busy_app_only_accepts_quit`, `progress_of_an_operation_appears_and_esc_cancels_it`, `running_job_is_job`.

**A9. An error on one file does not cancel the others;** whatever was not
done stays tagged and is reported.
Prevents: an unclear state after partial failures.
`tzw-core/src/ops.rs:619-639` (the loop goes on after every outcome except a cancel), `:805-849` –
Test: `delete_removes_files_and_failed_ones_keep_their_tag`, `a_vanished_source_is_reported_and_the_operation_continues`, `finish_job_keeps_conflicts_tagged_and_reports`.

**A10. Internal errors do not end the program.** A program error during a
keystroke, while polling an operation or while drawing is caught; viewer
and prompt are closed. After an error in a key or a poll the tree is read
again, if no operation and no log is running. While drawing, the tree is
left alone: the picture is drawn once more, and if that fails too, a
one-line error is shown. If an operation aborts internally, the tree is
read again as well.
Prevents: continuing to work on an inconsistent state.
`tzw-ui/src/session.rs:587-669`, `:945-948` –
Test: `a_panicking_key_is_contained_and_the_state_is_reset`, `a_panicking_poll_is_contained`, `a_panicking_render_falls_back_to_an_error_grid`, `the_viewer_is_closed_after_a_panic`, `a_runner_panicking_midway_leaves_a_consistent_app_and_relogs`.

**A11. The date filter works in local time, and after midnight no key acts
on yesterday's list.** Dates in the filter
(`=2026-12-16`, `TODAY`, `TODAY-n`) compare the date in the computer's
local time, for each file with its own daylight saving or standard time,
that is, the same date the file list shows. A filter with `TODAY`
follows the change of day: the clock of the user interface checks every
second whether the date has changed (not during an operation or while a
prompt is open), reads the list again and reports “New day: TODAY in
the filter is now …”, but only if the list changes as a result (or a Compare
filter ends). If the change of day only takes effect with a
keystroke, every key except plain cursor and scrolling movements is
discarded (no tagging, no file command on the old list); only the
next keystroke acts on the new list.
Prevents: commands for tagged files (A3) acting on files the filter
does not mean to show at all, or on the list of a past day.
`tzw-core/src/filter.rs:112-131`, `:187`, `tzw-core/src/localtime.rs:37-60`, `tzw-core/src/app/mod.rs:820-859`, `:990-994`, `:1289-1308`, `tzw-ui/src/gtk/mod.rs:329-342` –
Test: `a_date_spec_matches_the_local_date`, `today_is_the_local_date`, `a_tag_key_after_midnight_does_not_act_on_yesterdays_list`, `ctrl_t_after_midnight_tags_nothing`, `cursor_movement_after_midnight_moves_on_the_new_list`, `the_clock_tick_follows_midnight`, `the_tick_waits_while_a_prompt_is_open`, `rebasing_today_groups_the_specs_anew`.

**A12. The question for the new name changes nothing on the disk.**
Copy and Move first ask `Copy NAME as:` (for tagged files with the mask
`*.*`); only then comes `To:`. Esc cancels the whole command and leaves no
draft behind. An invalid mask beeps and shows the error in the prompt line.
Confirming the prefilled name of a file with a non-UTF-8 name unchanged
changes nothing (the file is not created under the U+FFFD spelling). On
Enter the file references are checked; if the list was read again while the
prompt was open, the command is cancelled.
Prevents: commands on a stale list; a name the user never typed.
`tzw-core/src/app/fileops.rs:1166-1195`, `:1197-1273`, `:1072-1082` –
Test: `every_copy_and_move_key_asks_as_before_to`, `esc_at_as_prompt_cancels_everything`, `esc_at_as_leaves_no_draft_behind`, `invalid_mask_beeps_and_shows_error`, `non_utf8_name_confirmed_unchanged_keeps_its_raw_name`, `stale_draft_is_refused_at_every_consuming_step`.

## B. Copying and moving

**B1. Nothing is overwritten without a chosen replace rule.** An
existing target remains, the source stays tagged and is reported as a
conflict.
`tzw-core/src/ops.rs:1112-1127` –
Test: `ask_reports_conflicts_and_changes_nothing_for_them`, `existing_target_file_asks_to_replace`.

**B2. Copies are first created as a temporary file** (`.tzw-copy-<pid>-<n>`,
created exclusively, mode 0600) in the destination folder and get their
name only when they are complete; on any error the temporary file is
removed.
Prevents: half files under the real name; a failed overwrite does not
destroy the old file.
`tzw-core/src/ops.rs:1303-1311`, `:1349-1370`, `:1413-1427` –
Test: `a_copy_never_exists_under_its_final_name_before_it_is_complete`, `failed_overwrite_keeps_the_existing_destination`.

**B3. Without replacing, the name is assigned atomically and without overwriting**
(`renameat2` with `RENAME_NOREPLACE`; where the file system cannot do that,
the name is first claimed exclusively, then renamed).
Prevents: overwriting a file that appeared between the check and the
completion.
`tzw-core/src/ops.rs:1391-1408` –
Test: `a_target_appearing_during_the_copy_is_never_replaced`.

**B4. Moving without replacing never replaces a target.** First `renameat2`
with `RENAME_NOREPLACE` (atomic; inode, owner and extended attributes
are kept), where that is not possible a hard link and removal, otherwise a
copy as in B2/B3. Only the first way is atomic, but none of them replaces a
target that has appeared in the meantime. Inode, owner and extended
attributes are kept only with the first two ways; the copy has the limits
of copies (see “Limits”).
`tzw-core/src/ops.rs:1154-1195`, `tzw-sys/src/fd.rs:539-559` (the rename Move uses, by descriptor and name), `tzw-sys/src/noreplace.rs:44-48` –
Test: `a_target_appearing_during_a_move_is_never_replaced`, `a_target_appearing_before_the_atomic_rename_is_never_replaced`, `move_uses_atomic_noreplace_even_when_hard_links_are_refused`, `move_falls_back_to_hard_link_when_noreplace_is_unsupported`, `move_copies_when_neither_noreplace_nor_hard_link_work`, `noreplace_refuses_an_existing_target`.

**B5. Moving by copying (to another file system, or where neither
`RENAME_NOREPLACE` nor hard links work) removes the source only when
the copy is complete, its size is right and it is on the disk – and only
as long as the source is still the copied file.** The copies wait and are
written to the disk together: one `syncfs` per destination file system
after every 1000 files or 256 MiB and at the end of the operation, also
after Esc (the finished copies are still completed).
The progress display (first menu line or waiting screen) then shows
“Writing to disk: <folder> …”. On FUSE destinations
(ntfs-3g, sshfs, exfat-fuse), which `syncfs` does not reach, and on the
file system of the source itself, each copy is written individually with
`fsync` (file and folder) and its source removed at once; in that case,
too, the progress display shows “Writing to disk”. Before removal the
source is looked at once more (device, inode, type, size, modification
time, and for a file with only one name also the inode change time); if it
differs, it is kept with “source changed after it was copied; kept”.
If writing to the disk fails, every affected source stays tagged
(“source kept: the copy could not be written to the disk …”); a copy that
replaced nothing is removed again, one that replaced a file is kept and is
reported as possibly incomplete.
Prevents: loss of the source on read, write or space errors, also on an
error that only occurs when the cache is written back, or on a power
failure or removal of the medium right after the move; loss of a file
that another program changed while it was being copied.
`tzw-core/src/ops.rs:511-521`, `:626-634`, `:642-644`, `:647-652`, `:733-801`, `:852-875`, `:1196-1243`, `:1444-1450`, `tzw-core/src/durable.rs:68-89`, `:126-134`, `:200-264`, `tzw-sys/src/durable.rs:83-87`, `tzw-ui/src/session.rs:200-205` –
Test: `move_across_filesystems_keeps_the_source_when_the_copy_fails`, `move_across_filesystems_keeps_the_source_on_a_short_copy`, `move_across_filesystems_falls_back_to_copy_and_delete`, `move_across_filesystems_flushes_once_before_removing_the_sources`, `a_failed_flush_keeps_every_waiting_source_and_removes_new_copies`, `a_failed_flush_over_a_replaced_file_keeps_the_copy_and_says_so`, `the_flush_comes_when_the_batch_is_full`, `each_destination_file_system_is_flushed_once_and_fails_alone`, `a_waiting_source_that_changed_is_kept`, `a_fuse_destination_is_flushed_file_by_file_with_fsync`, `a_failed_fsync_on_fuse_keeps_the_source`, `a_copying_move_on_one_file_system_removes_each_source_at_once`, `without_directory_fsync_the_file_system_is_synced`, `a_cancelled_cross_device_move_still_finishes_the_copied_files`, `hard_links_moved_in_one_batch_are_all_removed_after_the_flush`, `a_move_shows_when_it_writes_to_the_disk`.

**B6. A file is never copied or moved onto itself.**
Device and inode are compared, so this also holds across linked destination
paths and hard links; a link is never copied onto its own target file.
Copying then offers a numbered copy, moving refuses.
Prevents: emptying a file by copying it onto itself.
`tzw-core/src/ops.rs:1116-1121`, `:1245-1251`, `tzw-core/src/app/fileops.rs:1761-1796` –
Test: `copy_onto_itself_never_truncates_the_file`, `copy_onto_itself_through_a_symlinked_dest_is_detected`, `move_onto_itself_through_a_symlinked_dest_is_detected`, `a_hard_link_of_the_source_counts_as_the_same_file`, `a_symlink_is_never_copied_or_moved_onto_its_own_target`, `move_onto_itself_fails_and_keeps_the_file`, `copy_into_itself_offers_rename_seq_and_move_refuses`.

**B7. An operation never overwrites what it has written itself, and never
one of its sources not yet processed** (two files of the same name into a
flat destination folder; hard links under several names).
`tzw-core/src/ops.rs:537-555`, `:700-705`, `:1128-1135` –
Test: `a_file_written_in_this_run_is_never_overwritten_by_the_same_run`, `a_pending_source_is_never_replaced_by_another_file_of_the_run`, `same_names_into_a_flat_dest_with_skip_skip_the_second`.

**B8. A directory is never replaced by a file.**
`tzw-core/src/ops.rs:1136-1138` – Test: `an_existing_directory_is_never_replaced_by_a_file`.

**B9. Only regular files and links are copied.** FIFOs, devices and
sockets are refused before opening. The source is opened once
(`O_NOFOLLOW | O_NONBLOCK`) and must still be the same regular file
(device and inode); reading is done from exactly this descriptor.
Prevents: hanging on a FIFO, endless reading from `/dev/zero` and
copying a file that was exchanged before the copy began.
`tzw-core/src/ops.rs:1313-1316`, `:1328-1335`, `:1373-1389` –
Test: `special_files_are_not_copied`, `special_files_are_not_moved_across_filesystems`, `a_source_swapped_for_a_fifo_is_refused_without_hanging`, `a_source_replaced_by_another_file_is_not_copied_or_deleted`.

**B10. Copies never get setuid or setgid bits.**
`tzw-core/src/ops.rs:1438` – Test: `copies_drop_setuid_and_setgid_bits` (checks only where setuid can be set).

**B11. Symbolic links are copied as links**, not as content.
`tzw-core/src/ops.rs:1336-1347` – Test: `symlinks_are_copied_as_links`.

**B12. “Older” and “Diff” never exchange a file for a link or
vice versa** (their times and sizes are not comparable).
`tzw-core/src/ops.rs:1280` – Test: `older_and_diff_do_not_exchange_a_link_and_a_file`.

**B13. Cancelling with Esc takes effect between files and every 8 MiB within
a file;** the partial copy is removed, the file stays
tagged.
`tzw-core/src/ops.rs:352-367`, `:570-573`, `:1366-1369`, `:1435-1437` –
Test: `cancel_during_a_copy_removes_the_partial_file`, `cancel_mid_run_leaves_a_consistent_state`, `cancelled_job_message_and_tags`; the 8 MiB step in the function real_copy itself: no test (the test replaces the copier).

**B14. Copying or moving with folder structure into its own source branch is
refused unless the files get new names** (comparison of the resolved
paths). Without new names (`*.*`) a destination equal to or inside the
source branch is refused. With new names it is allowed, but a target that
is its own source is refused before anything is written (“Cannot copy:
PATH is its own target”; this check runs only when the destination lies in
the source branch); an existing target under the new name stays a conflict
(B20). The list of files is fixed at the start, so nothing nests endlessly.
Prevents: endless nesting; a file overwritten by its own copy.
`tzw-core/src/ops.rs:254-255`, `:275-277`, `:413-451` –
Test: `dest_inside_source_is_rejected_and_nothing_changes`, `dest_equal_to_the_base_is_rejected`, `structure_copy_into_the_source_branch_gives_a_message`, `unchanged_names_into_the_source_stay_refused`, `alt_copy_into_the_source_without_new_names_is_still_refused`, `a_target_that_is_its_own_source_is_refused_before_anything_is_written`, `alt_copy_whose_target_is_its_own_source_says_so`, `the_message_of_a_target_that_is_its_own_source`, `an_existing_target_under_the_new_name_in_the_same_directory_is_a_conflict`, `a_symlinked_destination_into_the_source_is_judged_by_its_target`, `current_and_full_with_new_names_into_the_source_work`, `relative_with_new_names_into_a_subdirectory_of_the_base_works`, `alt_copy_with_a_mask_into_the_same_directory_is_allowed`.

**B15. A destination that is a file or a dead link is refused.**
`tzw-core/src/ops.rs:406-412` –
Test: `dest_that_is_a_file_is_rejected`, `destination_that_is_a_file_gives_a_message_and_keeps_the_tags`; the dead link: no test.

**B16. Copying, moving, deleting and renaming files reach the file only
along the logged path.** The folder of the file is opened level by level
from the root of its drive, without following a symbolic link
(`O_PATH | O_DIRECTORY | O_NOFOLLOW`); the root itself may be a link,
since the user chose it. Everything else (looking at, removing, renaming)
happens in the opened folder, whatever happens to its path afterwards. If a
folder on the way has become a link in the meantime, the file is refused.
At the destination the same holds for the subfolders that Alt-Copy and
Alt-Move create; the typed destination itself may lead through a link.
Prevents: a folder that was replaced by a link after logging redirecting
a command to another place.
`tzw-core/src/listed.rs:1-18`, `:75-96`, `:120-153`, `tzw-core/src/listed.rs:56-72` (the subfolder is opened without following a link), `tzw-sys/src/fd.rs:41-43`, `:72-94` (`O_PATH | O_DIRECTORY`, `O_NOFOLLOW`), `tzw-core/src/ops.rs:537-545`, `:575-582`, `:1105-1108` –
Test: `delete_never_reaches_through_a_directory_swapped_for_a_link`, `move_and_copy_never_reach_through_a_directory_swapped_for_a_link`, `rename_never_reaches_through_a_directory_swapped_for_a_link`, `showall_delete_never_reaches_through_a_swapped_directory`, `a_destination_subdirectory_that_is_a_link_is_not_followed`, `a_destination_chosen_through_a_link_is_followed`, `a_tree_whose_root_is_a_link_still_works`, `a_file_that_is_a_link_is_handled_as_the_link`, `files_on_a_mounted_drive_are_still_deleted` (ignored).

**B17. Deleting, moving and renaming refuse a file that has changed since
it was logged.** Device, inode, type, size and modification time are
compared with the state of the display; if anything differs, the file
stays tagged and untouched, with “changed since it was logged, left
alone (F3 reads it again)”. This also holds if the file was replaced
between the per-file question of Ctrl-D and the execution. Copying does
not refuse; it copies the file as it is now. What TZreeWin itself has
renamed, moved or re-dated counts as logged.
Prevents: deleting or moving a file that another program has newly
created or rewritten under the same name after logging.
`tzw-core/src/durable.rs:91-101`, `:126-144`, `:176-185`, `tzw-core/src/ops.rs:1062-1070`, `:1099-1101`, `tzw-core/src/rename.rs:579-587`, `:671-689` (a renamed file counts as logged), `tzw-core/src/newdate.rs:483-521` (so does a re-dated one) –
Test: `a_replaced_file_is_neither_deleted_nor_moved_nor_renamed`, `a_rewritten_file_is_not_deleted`, `copy_takes_a_rewritten_file_as_it_is_now`, `unchanged_files_next_to_a_changed_one_are_still_handled`, `a_move_by_copy_checks_the_listing_too`, `a_file_replaced_before_the_per_file_answer_is_kept_and_stays_tagged`, `a_file_renamed_by_the_program_can_then_be_deleted`, `a_file_dated_by_the_program_can_then_be_moved`, `a_new_date_on_one_hard_link_updates_the_other_listed_name`, `a_listing_with_whole_second_times_still_matches`.

**B18. A new target name must be a plain file name.** Empty, `.`, `..`, a
name with `/` or with a NUL character is refused, and so is a list of names
that does not fit the files. The check is in `ops::validate`: it runs as
soon as the destination is known (message e.g. “Cannot copy: bad target
name ..”) and again at the start of the job; nothing is written before.
Prevents: a typed name leading out of the destination folder or onto the
folder itself or the one above it.
`tzw-core/src/ops.rs:263-268`, `:454-458`, `:462-471`, `:529-536`, `tzw-core/src/app/fileops.rs:1564-1594` –
Test: `bad_target_names_are_refused`, `target_names_length_mismatch_is_refused`, `more_names_than_items_are_refused`, `bad_target_names_are_refused_before_the_job`.

**B19. With new names, two files never get the same target path; this is
refused before the first write.** The message is “Cannot copy: two files
would get the same name (PATH)”. The final paths are compared (destination,
folders of the path mode, name): with Alt-C and Alt-M (Full, Current or
Relative) only equal names in the same folder count (the check at `To:` is
repeated after the path mode is chosen). A file listed twice counts with its
first name. Without new names (`*.*` unchanged) there is no such check: a
second file of the same name finds the first one written in this run and
stays tagged as a conflict (B7) with Y or N; with D or O likewise if the rule
would replace the existing file, otherwise it is skipped; with R it is stored
as `name(2).ext`; with V it is skipped.
Prevents: a mask like `x.*` over several files silently replacing one file
with another.
`tzw-core/src/ops.rs:460-486`, `tzw-core/src/app/fileops.rs:1564-1594` –
Test: `duplicate_target_names_are_refused_before_anything_is_written`, `duplicate_check_is_per_destination_directory`, `duplicate_names_refused_with_message`, `alt_copy_fixed_name_is_refused_when_two_files_of_one_directory_clash`, `alt_copy_mask_with_equal_names_in_two_directories_is_fine_for_full_paths`, `an_item_listed_twice_is_handled_once_with_its_first_name`, `items_outside_the_base_with_names_are_outside_base_not_duplicates`.

**B20. An existing target under the new name stays untouched.** It is
treated like any other: the source stays tagged and is reported as a
conflict; the replace rules (Y, O, D, V, R) apply to the new name. The
questions “File exists” and “Cannot copy … into itself” name the target,
not the source. Copying under a new name into the file's own folder is
allowed (no clash with the file itself). Chains in one job (`a`→`b`,
`b`→`c`) depend on the order: a source that has not had its turn is never
replaced, one that has been handled can be.
`tzw-core/src/ops.rs:163-171`, `:1109-1144`, `tzw-core/src/app/fileops.rs:1761-1796` –
Test: `existing_target_under_new_name_is_a_conflict_and_untouched`, `replace_rules_apply_to_the_new_name`, `single_file_exists_prompt_names_new_target`, `a_hard_link_under_the_new_name_names_the_target`, `target_name_into_same_directory_is_allowed_for_copy`, `copy_into_own_directory_under_a_new_name_goes_straight_through`, `chains_a_to_b_and_b_to_c_in_one_directory_lose_nothing`.

## C. Deleting files

(Prompts see A1 to A4; path and state of the file see B16 and B17.)

**C1. Deleting files never removes a directory;** a link is removed as a
link, its target remains.
`tzw-core/src/ops.rs:1062-1070`, `tzw-core/src/app/fileops.rs:1062-1068` – no test.

## D. Renaming files

**D1. Renaming never overwrites.** An existing target is a conflict;
the name is assigned atomically with `RENAME_NOREPLACE`, otherwise via a
hard link or an exclusive copy, which never replace either. If removing
the old name fails after the link, the only name is kept.
`tzw-core/src/rename.rs:579-669` –
Test: `existing_target_is_a_conflict_not_overwritten`, `a_target_appearing_before_the_atomic_rename_is_never_replaced`, `exclusive_copy_fallback_never_replaces_an_intruder`, `failed_unlink_after_link_keeps_the_only_link`, `rename_is_atomic_when_hard_links_are_refused`.

**D2. Chains and cycles lose nothing.** `a→b, b→c` works because
`a` waits until `b` is free; cycles (`a↔b`) and two files to the same
name are reported as conflicts.
`tzw-core/src/rename.rs:574-577`, `:797-817`, `:853-867` –
Test: `chain_a_to_b_and_b_to_c_loses_nothing`, `swap_cycle_is_reported_and_nothing_is_lost`, `two_files_to_the_same_name_second_conflicts`.

**D3. Invalid names** (empty, with `/` or NUL, `.` and `..`) are refused for
that file, the rest continues.
`tzw-core/src/rename.rs:529-539` –
Test: `invalid_new_names_fail_and_run_continues`, `dot_new_name_is_rejected`.

**D4. Preview with a question per file** (F4 in the rename line): every
name change `old -> new` is confirmed individually, before the first
rename.
`tzw-core/src/app/fileops.rs:2142-2172` – Test: `f4_previews_each_rename`.

**D5. Names that are not UTF-8 are kept byte for byte.**
`tzw-core/src/rename.rs:8-14`, `:81-110` –
Test: `find_replace_non_utf8_is_lossless`, `rename_mask_keeps_the_raw_bytes_of_a_non_utf8_name`.

**D6. Renaming by copying removes the old name only when the
copy is on the disk and the file is still the copied one** (this
way is taken only where the file system can do neither `RENAME_NOREPLACE` nor
hard links). The copy is written with `fsync`; if that fails
or the file changed while it was being copied, the copy is
removed again and the file keeps its old name. Path and state of the
file before renaming: B16, B17.
`tzw-core/src/rename.rs:619-662` –
Test: `the_copy_fallback_flushes_before_the_old_name_is_removed`, `a_failed_flush_keeps_the_old_name_and_removes_the_copy`, `a_file_changed_while_it_was_copied_keeps_its_old_name`, `renames_without_a_copy_do_not_flush`.

## E. Directory commands (make, rename, delete, Prune, Graft, Mirror)

**E1. Directory commands work through directory descriptors and follow
no symbolic link below the tree root.**
Prevents: a folder that has been replaced by a link in the meantime
redirecting the action to another place.
`tzw-core/src/dirops/mod.rs:394-409`, `tzw-sys/src/fd.rs:72-94` –
Test: `make_does_not_go_through_a_symlink`, `delete_of_a_directory_replaced_by_a_symlink_is_refused`, `neither_a_symlink`.

**E2. The prompt is bound to the directory** (tree id, name, device
and inode) and is checked again on confirming and on execution.
`tzw-core/src/dirops/mod.rs:266-272`, `:411-431`, `tzw-core/src/app/dirops.rs:468-481`, `:497-500` (checked on confirming) –
Test: `a_tree_change_behind_an_open_prompt_is_refused`, `another_directory_of_the_same_name_on_disk_is_refused`, `a_relog_while_a_prompt_is_open_cancels_it`.

**E3. Making a directory accepts only levels below the current folder**, no
absolute paths, no `..`; an existing name is left unchanged.
`tzw-core/src/dirops/mod.rs:82-100`, `:433-444` –
Test: `make_refuses_absolute_parent_and_empty_names`, `make_of_an_existing_name_changes_nothing`.

**E4. Renaming accepts only a plain name and replaces nothing**
(`RENAME_NOREPLACE`; where the file system cannot do that, it is checked
beforehand, and then only an empty folder created at that very moment
could be replaced).
`tzw-core/src/dirops/mod.rs:102-109`, `:446-451`, `tzw-sys/src/fd.rs:148-182` –
Test: `rename_refuses_bad_names_and_never_replaces`, `rename_does_not_replace_a_directory_that_appeared_after_the_prompt`.

**E5. Delete (D) removes only empty directories;** whether a directory is
empty is checked on the disk, not in the display, and `rmdir` fails anyway
on a folder that is not empty.
`tzw-core/src/app/dirops.rs:166-186`, `tzw-core/src/dirops/mod.rs:453-462` –
Test: `delete_of_a_non_empty_directory_beeps_and_names_prune`, `delete_judges_emptiness_by_the_disk_not_the_tree`.

**E6. The root of the tree is never renamed, deleted, pruned or
moved.**
`tzw-core/src/app/dirops.rs:113-120`, `:150`, `:167`, `:189`, `:230` –
Test: `rename_of_the_tree_root_is_refused`, `delete_is_cancelled_by_n_and_esc_and_refused_for_the_root`, `graft_refuses_itself_its_parent_an_existing_name_and_the_root`.

**E7. Prune (Alt-P) requires the typed word “prune”** (upper or
lower case does not matter); anything else cancels. The question shows the
full path and warns if parts of the branch are not logged and therefore
not visible.
`tzw-core/src/app/dirops.rs:188-217`, `tzw-core/src/app/prompt.rs:235-243`, `tzw-ui/src/render/menu.rs:425-441` (the warning) –
Test: `prune_deletes_the_branch_after_the_word`, `prune_is_cancelled_by_anything_else`, `prune_prompt_names_the_path_and_warns_about_unlogged_parts`.

**E8. `/`, the home directory and every directory above it are never
pruned or moved** – checked in the dialog and once more in the
operation, by device and inode (other spellings do not help).
`tzw-core/src/dirops/mod.rs:116-138`, `tzw-core/src/dirops/prune.rs:21-25`, `tzw-core/src/dirops/transfer.rs:334-336`, `tzw-core/src/app/dirops.rs:196-199`, `:236-239` (the dialog) –
Test: `prune_refuses_the_root_the_home_directory_and_its_ancestors`, `the_operation_itself_refuses_the_home_directory_too`, `the_protected_list_is_checked_against_the_identity_too`, `graft_refuses_the_home_directory_and_its_ancestors`.

**E9. Prune removes entry by entry**, enters only the directory it has
just checked, removes links as links and never enters another
file system (`openat2` with `RESOLVE_NO_XDEV`, not a bind mount
either; nor a btrfs subvolume with its own device number).
On kernels without `openat2` (before Linux 5.6) only the device numbers
are compared; a bind mount of the same file system that only appears
during the operation is then not detected (earlier ones are detected by the
mount list at the start, F1; what has changed since the question, F2).
Prevents: deleting beyond the branch shown, on mounted
media or through links.
`tzw-core/src/dirops/prune.rs:45-84`, `tzw-sys/src/fd.rs:184-242` –
Test: `prune_removes_links_and_never_what_they_point_to`, `a_directory_swapped_for_a_symlink_during_the_walk_is_not_entered`, `a_directory_swapped_for_another_one_during_the_walk_is_left`, `a_mounted_file_system_is_not_entered`, `another_device_is_not_entered_even_without_a_mount`, `prune_does_not_enter_a_bind_mount` (ignored); the bind mount is already in the mount list there and refused by F1 before the walk; `RESOLVE_NO_XDEV` for one that only appears during the run: no test.

**E10. Whatever lies deeper than 256 levels is left untouched with a message;**
the rest of the branch is processed (a Graft to another
file system then keeps the whole source).
`tzw-core/src/dirops/prune.rs:14-19`, `:45-48`, `tzw-core/src/dirops/transfer.rs:111-114` – Test: `a_very_deep_branch_is_reported_not_crashed_on`.

**E11. Graft and Mirror detect a destination inside the source by device
and inode**, also through links and bind mounts, and check every opened
directory.
`tzw-core/src/dirops/transfer.rs:279-301`, `:340-351`, `:386-391`, `:552-569`, `:183-197` (every opened directory) –
Test: `graft_refuses_itself_its_parent_an_existing_name_and_the_root`, `a_destination_inside_the_source_is_refused`, `the_operation_itself_creates_nothing_inside_the_source`, `a_destination_that_is_a_bind_mount_of_the_branch_is_refused` (ignored).

**E12. A destination with `..` after a level that does not exist yet is
refused**, before anything is created.
`tzw-core/src/dirops/mod.rs:140-157` –
Test: `dot_dot_after_a_missing_level_is_refused_and_nothing_is_made` (Graft and Mirror).

**E13. Graft never replaces an existing target** (`RENAME_NOREPLACE`; without
support for it the same restriction as for E4 applies).
`tzw-core/src/dirops/transfer.rs:352-362` –
Test: `graft_does_not_replace_what_appeared_after_the_prompt` (it hits the check before, `tzw-core/src/dirops/transfer.rs:355`; `RENAME_NOREPLACE` itself against a target that only appears afterwards: no test).

**E14. Graft to another file system deletes only when everything is copied,
checked at the destination (type and size of every entry) and written to the
disk with `syncfs`** – and then only what it has copied itself, each
file only if it is unchanged since then (inode, size, times). It
never deletes recursively. If the copy is incomplete, the whole source remains.
`tzw-core/src/dirops/transfer.rs:375-519` –
Test: `an_abort_keeps_the_whole_source_and_leaves_no_partial_file`, `a_damaged_copy_keeps_the_whole_source`, `what_changed_or_appeared_after_it_was_copied_is_not_deleted`, `a_special_file_keeps_the_whole_source`, `an_unreadable_file_keeps_the_whole_source`, `a_directory_swapped_for_a_symlink_is_neither_copied_nor_deleted`, `a_copying_graft_does_not_enter_a_bind_mount_and_keeps_the_source` (ignored); the bind mount is already refused by the mount check there; that it is written to the disk (syncfs, `tzw-core/src/dirops/transfer.rs:412`): no test.

**E15. Mirror never writes into the source:** no source file is replaced,
a link is never written through to its target file, a file and a directory
are never exchanged, a file and a link only under “Always”, hard links of
the source are left untouched.
`tzw-core/src/dirops/transfer.rs:165-276` –
Test: `a_file_of_the_source_is_never_replaced`, `a_link_never_replaces_the_file_it_points_to`, `links_are_copied_as_links_and_never_written_through`, `a_file_and_a_directory_are_never_exchanged`, `a_file_and_a_link_are_only_exchanged_under_always`, `a_hard_link_to_a_source_file_is_left_alone`.

**E16. Mirror copies only what is logged, and says so in the
question;** if the disk differs from the display (file instead of folder),
the entry is not copied but reported. Mount points in the branch are
skipped.
`tzw-core/src/dirops/transfer.rs:75-99`, `:139-144`, `tzw-core/src/app/dirops.rs:261-262`, `tzw-core/src/app/prompt.rs:244-253` (“not fully logged” in the question) –
Test: `only_logged_directories_are_copied_and_the_prompt_says_so`, `mirror_does_not_copy_across_a_mount_point`; that an entry that differs on the disk is reported instead of copied: no test.

**E17. Cancelling Graft or Mirror leaves no partial file and a
tree that matches the disk.**
`tzw-core/src/dirops/mod.rs:318-354` (the tree is read again), `tzw-core/src/ops.rs:1364-1370` (no partial file) –
Test: `an_abort_leaves_no_partial_file_and_a_true_tree`, `a_partial_prune_leaves_a_true_tree_and_the_other_tags` (this is a Prune with a failure, neither a cancel nor a Graft or Mirror).

## F. Mount points, drives and network

**F1. A mount point is never renamed, deleted, pruned or
moved; a branch that contains one is never renamed, pruned
or moved.** The mount list is read again beforehand.
`tzw-core/src/dirops/mod.rs:165-197`, `tzw-core/src/app/dirops.rs:100-111` –
Test: `mount_points_are_never_renamed_deleted_pruned_or_grafted`, `a_branch_holding_a_mount_point_is_not_pruned_or_grafted`, `a_directory_holding_a_mount_point_is_not_renamed`, `a_mount_appearing_later_is_honoured_before_a_prune`, `a_mounted_directory_itself_is_neither_pruned_nor_grafted` (ignored).

**F2. Every writing operation reads the mount list again at its start** and
does nothing if a mount point at, above or below its sources or its
destination has changed (delete, copy, move, rename,
permissions, date, pack, unpack, directory commands). If the list cannot
be read (no `/proc`), it does nothing either: an unreadable list does not
count as an empty one.
Prevents: deleting on a medium that was mounted there after the
question.
`tzw-core/src/app/fileops.rs:343-362`, `tzw-core/src/dirops/mod.rs:252-265`, `tzw-core/src/tree.rs:772-791`, `tzw-core/src/mounts.rs:192-209`, `:211-223`, `:413-420` –
Test: `delete_confirmed_after_another_filesystem_was_mounted_deletes_nothing`, `a_mount_swapped_between_the_question_and_the_work_stops_the_work`, `a_copy_is_refused_while_the_mount_list_cannot_be_read`, `a_delete_is_refused_while_the_mount_list_cannot_be_read`, `a_mount_list_that_stops_being_readable_refuses_the_next_command`, `every_writing_request_is_refused_while_the_mount_list_cannot_be_read`, `delete_after_a_filesystem_was_mounted_over_the_directory_deletes_nothing` (ignored), `delete_after_another_filesystem_replaced_the_mount_deletes_nothing` (ignored), `copy_after_a_filesystem_was_mounted_over_the_destination_copies_nothing` (ignored), `without_proc_a_copy_is_refused_because_the_mount_list_cannot_be_read` (ignored).

**F3. A mount point is recognised by its identity** (mount id,
device, directory, file system type and, from Linux 6.8, the mount id
that is never reused; it is not asked of network and FUSE file systems), so
that another file system at the same place is not taken for the old one.
`tzw-core/src/mounts.rs:132-149`, `:211-223`, `:432-459`, `:461-471`, `tzw-sys/src/mounts.rs:15-33` –
Test: `another_filesystem_at_the_same_mount_point_drops_its_drive`, `a_new_filesystem_of_the_same_kind_at_the_same_place_is_told_apart` (ignored).

**F4. No directory is held in memory twice.** Every mount point is
a boundary; its content is read only from its own drive,
linked paths are resolved.
Prevents: the same path appearing twice and being tagged and
changed twice. (Hard links and a bind mount whose source is logged as
another drive do, however, show the same file under two paths.)
`tzw-core/src/tree.rs:685-700`, `:805-832`, `:1507-1509` –
Test: `a_mount_point_is_a_door_whose_content_is_never_read`, `mounts_appearing_and_vanishing_never_put_a_directory_in_two_drives`, `a_symlinked_path_is_no_second_copy`.

**F5. If a mount point changes, everything that was read there is
discarded, tags included;** a logging result during which a mount changed
is not taken over.
`tzw-core/src/tree.rs:714-764`, `tzw-core/src/app/mod.rs:475-501` –
Test: `a_swapped_mount_releases_the_drive_shown_and_says_so`, `a_log_that_ran_while_its_mount_changed_is_discarded`, `a_filesystem_mounted_above_the_drive_drops_what_was_read` (ignored), `a_log_that_read_the_directory_before_a_mount_is_not_installed` (ignored).

**F6. Alt-R asks before a drive with tagged files is
released.**
`tzw-core/src/app/drives.rs:659-694` – Test: `alt_r_releases_the_current_drive_and_asks_if_files_are_tagged`.

**F7. Unmounting only after a prompt, never forced, and only if no
other drive lies on the same medium;** a busy medium
stays mounted, with a message.
`tzw-core/src/app/drives.rs:680-687`, `:696-761`, `:535-537`, `tzw-ui/src/gtk/volumes.rs:271-304` –
Test: `alt_r_on_a_share_asks_whether_to_unmount`, `alt_r_does_not_unmount_what_another_drive_lies_on`, `alt_r_unmounts_through_the_service_and_reports_busy`.

**F8. Mounting is done as the user via GIO/GVfs**, as in the file manager;
nothing as root, nothing in `/etc/fstab`; only `smb://` and `sftp://`.
`tzw-ui/src/gtk/volumes.rs:186-255`, `tzw-core/src/volumes.rs:35-52` –
Test: `a_volume_that_is_not_mounted_is_mounted_then_logged`, `an_address_is_mounted_and_its_password_is_kept_nowhere`, `what_is_no_address_or_cannot_be_mounted`.

**F9. A password typed into the address is given only to the first
password question and after Enter is stored or shown nowhere**
(history, settings, messages, header lines; while typing it is shown in
the line).
`tzw-core/src/volumes.rs:59-71`, `:90-109`, `:132-141`, `tzw-core/src/app/drives.rs:446-458`, `tzw-ui/src/gtk/volumes.rs:311-343` –
Test: `an_address_is_mounted_and_its_password_is_kept_nowhere`, `a_password_with_a_slash_is_kept_nowhere_and_a_mistyped_one_hidden`, `passwords_with_separators_never_survive`, `addresses_are_parsed_and_shown_without_password`; that the password is given only to the first password question (prefill in the GTK layer): no test.

## G. Permissions (A) and date (N)

**G1. Changing permissions follows no link.** The target is opened level by
level with `O_NOFOLLOW`, must still be the same file (for files, device
and inode from the display, for folders as at the time of the question) and
is changed through exactly this descriptor; links
are skipped; no recursion into subfolders.
Prevents: changing the permissions of a foreign file that a link points to
or that has taken the place in the meantime.
`tzw-core/src/chmod.rs:176-234`, `:200-218`, `tzw-sys/src/target.rs:32-48`, `:79-83` –
Test: `a_on_a_link_is_refused_and_its_target_left_alone`, `a_file_swapped_for_a_link_after_the_prompt_is_not_followed`, `a_directory_on_the_way_swapped_for_a_link_is_not_followed`, `another_file_of_the_same_name_is_not_changed`, `ctrl_a_changes_the_tagged_files_and_skips_links`, `attributes_of_a_file_replaced_since_the_listing_are_left_alone`, `a_file_swapped_in_between_the_check_and_the_change_keeps_its_mode`.

**G2. Changing the date follows the same principle:** no link is followed or
changed, the target must be the same file.
`tzw-core/src/newdate.rs:434-481`, `tzw-sys/src/target.rs:85-102` –
Test: `a_symbolic_link_is_skipped_with_the_reason`, `a_target_not_identified_at_the_start_says_so`, `a_vanished_file_is_reported_and_the_run_goes_on`, `the_date_of_a_file_replaced_since_the_listing_is_left_alone`, `a_file_swapped_in_between_the_check_and_the_change_keeps_its_date`.

**G3. Enter on the unchanged time changes nothing** (the line cannot
show fractions of a second and would otherwise delete them).
`tzw-core/src/app/newdate.rs:281-298`, `:315`, `:326-329` – Test: `enter_on_the_unchanged_time_changes_nothing`.

**G4. A time that cannot be represented is an error for that file only.**
`tzw-core/src/newdate.rs:428-430`, `:449-453`, `tzw-sys/src/target.rs:104-116` – Test: `an_overflow_is_an_error_for_that_file_only`.

## H. Archives (pack, unpack, view)

**H1. Every name in the archive is checked.** Empty names, NUL, absolute paths,
drive specifications (`C:`), every `..` (also with `\` as separator), names over
4096 bytes or 128 levels end the unpacking; for all formats before the
first byte is written (for TAR the program reads the whole archive once
beforehand, see H14). In the archive view such members are skipped and
counted instead (H14).
Prevents: writing outside the destination folder (“Zip Slip”).
`tzw-archive/src/safe.rs:23-88`, `tzw-archive/src/lib.rs:1100-1125` –
Test: `safe_member_path_rules`, `tar_unsafe_names_are_refused`, `zip_unsafe_names_are_refused_before_anything_is_written`, `sevenz_unsafe_names_are_refused`, `overlong_and_too_deep_names_are_refused_everywhere`.

**H2. Symbolic links, devices and FIFOs from archives are never
created;** a hard link only as a copy of a file that was unpacked in the
same run.
Prevents: a link in the archive redirecting later files to the outside.
`tzw-archive/src/safe.rs:272-353` –
Test: `zip_symlink_member_is_not_created`, `tar_symlink_escape_is_neutralised`, `tar_hard_links_become_copies_of_extracted_members`.

**H3. A link that already lies in the destination folder is never followed:** every
level is entered with `openat(O_NOFOLLOW | O_DIRECTORY)`.
`tzw-sys/src/at.rs:30-57`, `tzw-archive/src/safe.rs:197-215` – Test: `existing_symlink_in_dest_is_not_followed`.

**H4. Unpacked files are created as a temporary file** (`O_CREAT | O_EXCL
| O_NOFOLLOW`) and get their name without overwriting, unless the
chosen rule wants that; a cancelled member leaves nothing behind.
`tzw-archive/src/safe.rs:359-483`, `:523-536`, `tzw-sys/src/at.rs:100-118` –
Test: `cancel_inside_a_large_file_leaves_nothing_partial`, `conflict_policies`.

**H5. No setuid, setgid or sticky bits from archives;** the umask
applies, folders are created with 0755.
`tzw-archive/src/safe.rs:210`, `tzw-sys/src/at.rs:112` –
Test: `setuid_bits_are_stripped`; that the umask applies and folders get 0755: no test.

**H6. Unpacking leaves space free.** It stops with a message before the free
space falls below min(max(5 %, 1 GiB), 10 %) of the file system or the
free inodes below max(5 %, 10 000); every file costs at least one
block.
Prevents: a full system disk, decompression bombs.
`tzw-archive/src/lib.rs:399-444`, `tzw-archive/src/safe.rs:217-238`, `:503-506` –
Test: `free_space_headroom`, `inode_budget_is_kept`, `size_cap_stops_a_bomb_without_partial_file`, `empty_files_and_directories_are_charged_a_block`, `the_destination_file_system_sets_the_budget`, `tar_pax_size_counts_against_the_size_cap`.

**H7. Memory, entries and time are limited:** decoder memory 512 MiB,
at most 2 million entries, archive listings in the viewer with 2 s, 100 000
entries and 16 MiB; no buffer is sized according to a size field from the
archive.
`tzw-archive/src/lib.rs:89-110`, `tzw-archive/src/tar.rs:31`, `:106-113`, `:254-258`, `tzw-core/src/app/archive.rs:84`, `:525-661` –
Test: `listing_caps_entries_and_counts_the_rest`, `listing_caps_bytes`, `listing_deadline_applies_inside_a_huge_member`, `sevenz_listing_header_is_bounded`, `real_caps_are_the_reviewed_ones`, `long_name_and_pax_data_are_read_only_up_to_the_cap`, `tar_oversized_extension_headers_are_refused`.

**H8. Damaged archives result in an error message, not a crash;
encrypted ZIP members are skipped with a reason, an encrypted 7z archive
is refused as a whole.**
`tzw-archive/src/safe.rs:266-271`, `tzw-archive/src/sevenz.rs:59-61`, `:109-113` –
Test: `damaged_archives_are_errors_not_panics`; encrypted members and archives: no test.

**H9. An existing archive is replaced only after a prompt;** its
permissions are kept.
`tzw-core/src/app/archive.rs:312-327`, `tzw-archive/src/lib.rs:1248-1250`, `:1315-1321` –
Test: `existing_archive_asks_before_replacing`, `create_refuses_existing_output_and_overwrites_on_request`, `replacing_an_archive_keeps_its_mode`.

**H10. An archive is never packed into itself** (device and inode, also
through links).
`tzw-archive/src/lib.rs:1251-1287`, `tzw-core/src/app/archive.rs:290-306` –
Test: `create_refuses_to_write_into_a_source`, `packing_into_a_link_to_a_source_is_refused`.

**H11. Packing stores no links and special files;** every source is opened
without following links and without blocking, must still be the same file
and delivers exactly the expected size.
`tzw-archive/src/lib.rs:1288-1295`, `:1388-1447`, `tzw-sys/src/at.rs:120-128` –
Test: `create_skips_symlinks_and_specials_and_refuses_unsafe_names`; that the source must remain the same file and deliver exactly the expected size: no test.

**H12. A new archive is created as a temporary file, written to the disk
(`sync_all`) and only then gets its name;** on error
or cancellation there is no archive, the tags remain.
`tzw-archive/src/lib.rs:1314-1366`, `tzw-archive/src/zip.rs:181`, `tzw-archive/src/tar.rs:510`, `tzw-archive/src/sevenz.rs:214` –
Test: `cancelled_pack_leaves_no_archive_and_keeps_tags`.

**H13. Unpacking from the archive tree takes exactly the chosen members,
and for duplicate names the last one counts.** A file is exactly that
member, a directory is its branch (no match on the beginning of a name).
If a path occurs several times, only the last member counts, its kind
included (if a link of the same name follows a file, no file is made); if
a directory has the path, it wins and the file is skipped with a reason.
The tree shows the same.
Prevents: a covered earlier member reaching the disk after all, and a name
matching more than the tree shows.
`tzw-archive/src/lib.rs:1161-1194`, `:1073-1154`, `tzw-core/src/archive_tree.rs:243-334` –
Test: `a_file_selects_only_itself_and_a_directory_its_branch`, `the_last_member_of_a_path_wins_in_tar_and_zip`, `the_last_members_kind_wins_too`, `a_directory_beats_a_file_of_its_path_in_either_order`, `duplicates_show_the_last_member`, `file_and_directory_of_one_name_keep_the_directory`.

**H14. Unsafe names are skipped and counted when unpacking from the
archive tree, never written.** They are checked as in H1, but one bad name
does not make the archive unusable; all names are checked before the
first byte is written (for TAR by reading the whole archive). The tree does
not show such members, the message counts them. Without this mode (the
library's default) the archive is refused as in H1.
Prevents: writing outside the destination folder (“Zip Slip”) even when an
archive is mixed.
`tzw-archive/src/lib.rs:1112-1125`, `tzw-core/src/app/extract.rs:700-705`, `tzw-core/src/archive_tree.rs:243-249` –
Test: `unsafe_names_refuse_by_default_and_are_counted_when_skipped`, `a_hostile_archive_writes_nothing_outside_the_destination`, `a_hostile_tar_shows_only_safe_names`, `unsafe_names_are_left_out_and_counted`.

**H15. An open archive does not touch the disk and allows only permitted
commands.** The tree is built from the archive alone (no directories of the
disk, an empty list of mount points, reading a directory again returns at
once). Every command that reads, writes, deletes, starts programs or means
another tree answers “Not available inside an archive”. The list of
permitted commands is an exhaustive `match` without a catch-all arm: a new
command does not compile until it has been decided.
Prevents: a command meant for the disk (Delete, Move, Prune ...) acting on
the archive's invented paths or on the tree behind it.
`tzw-core/src/app/archive_session.rs:131-183`, `:569-590`, `tzw-core/src/archive_tree.rs:162-214`, `tzw-core/src/tree.rs:308-345`, `tzw-core/src/app/mod.rs:1121-1124` –
Test: `every_refused_key_is_refused_in_every_window`, `allowed_keys_do_not_touch_the_disk`, `esc_in_the_directory_window_restores_the_real_tree`.

**H16. Reading an archive as a tree is bounded:** at most 100 000
entries (directories count too, so a name with 128 levels cannot make
millions of them), 16 MiB of names and 2 seconds. What lies beyond is
missing, and the message on opening says so.
Prevents: memory and time use by a small, malicious archive.
`tzw-core/src/archive_tree.rs:67-93`, `:162-214` –
Test: `listing_limits_make_the_tree_incomplete`, `deep_names_are_bounded_by_the_entry_limit`.

**H17. An archive that changes after it was opened or while it is being
unpacked is refused.** When it is opened and after every F3 the program
records device, inode, type, size and modification time of the archive file
(taken before reading). Before C, Ctrl-C, Alt-C (at the start and once more
before the job) and before V and O it is compared; if anything differs or
the file is gone, nothing is unpacked: “The archive changed since it was
opened; press F3 to read it again”. Within one job the first pass remembers
name and kind of every member; if the second pass differs, the job ends with
“the archive changed during the extraction” before another member is
written.
Prevents: an archive that is swapped after opening or after the names were
checked unpacking unchecked members, or other ones than the tree shows.
`tzw-archive/src/lib.rs:983-989`, `:1032-1043`, `tzw-core/src/app/archive_session.rs:72-82`, `:250-271`, `:356`, `:598`, `tzw-core/src/app/extract.rs:159`, `:204`, `:389-393`, `:533-535` –
Test: `an_archive_changed_between_the_passes_is_refused`, `every_extraction_refuses_a_changed_archive`, `a_change_while_the_prompt_is_open_is_refused_at_the_end`, `f3_takes_the_changed_archive_as_the_new_one`.

**H18. Unpacking from an open archive never overwrites the archive
itself.** Before the job it is checked whether a destination is the same
file as the archive (device and inode, also through links); then the
command ends with “Cannot extract ... over the archive itself”. If the name
of the first level exists in the destination as a file, it also ends
before the job.
Prevents: a replaced archive that is still being read.
`tzw-core/src/app/extract.rs:486-518`, `:456-470` –
Test: `a_member_never_replaces_the_open_archive`, `current_into_a_file_of_the_first_levels_name_is_refused_before_the_job`.

**H19. A TAR archive is read by its headers; within the limits listed
under “Limits”, what cannot be read reliably is refused or listed and
skipped, and sparse data is not unpacked as file content.** The program steps from header to header itself, not
the library. A pax `size` record applies to the next member (also to links
and directories): members over 8 GiB packed with `tar --format=posix` are
listed and unpacked completely. An invalid pax size, a size in a global pax
header, a second pax header after one that carries a `size` or a
`GNU.sparse.*` record (otherwise the second replaces the first, as in GNU
tar), a size field above `i64::MAX` and an
unreadable size field (also with a pax size) are errors (“damaged”); if the
data is shorter than the size it ends with “member data cut off”, with
nothing written. Links, devices, directories and FIFOs (types 1 to 6) with a
size in the header but no data count as size 0, as in GNU tar. Old GNU
sparse members (`S`) and pax sparse files (`GNU.sparse.*`) are listed (the
extension blocks of the map are read past, up to 64 MiB), the members after
them stay visible, and they are never unpacked: skipped with “special file
not extracted”. NUL padding ends the pax records.
Prevents: members behind a wrongly measured member vanishing without a
message (for the cases covered), and the data of a sparse file being unpacked
as its content.
`tzw-archive/src/tar.rs:31`, `:37`, `:106-113`, `:124-134`, `:139-146`, `:151-154`, `:160-173`, `:179-217`, `:230-248`, `:254-357`, `:366-372`, `:381`, `:391-413`, `:417-421`, `:435-438`, `:475-476` –
Test: `tar_pax_size_overrides_the_header_size`, `tar_pax_size_counts_against_the_size_cap`, `tar_pax_size_over_8_gib_without_the_data_is_an_error`, `tar_bad_pax_size_is_an_error`, `tar_pax_size_applies_to_the_next_member_only`, `tar_pax_size_in_a_global_header_is_refused`, `tar_pax_size_followed_by_another_pax_header_is_refused`, `tar_gnu_binary_size_field_is_read`, `tar_damaged_header_block_is_an_error`, `tar_oversized_binary_size_field_is_an_error`, `tar_pax_size_does_not_excuse_a_bad_size_field`, `tar_pax_size_counts_for_members_of_every_type`, `tar_global_header_padding_is_accepted_and_damage_refused`, `tar_oversized_extension_headers_are_refused`, `tar_members_after_a_gnu_sparse_member_are_listed`, `tar_sparse_flag_counts_only_in_a_gnu_sparse_header`, `tar_cut_off_sparse_map_is_an_error_after_the_member`, `tar_pax_sparse_members_are_skipped_with_a_reason`, `tar_size_field_of_members_without_data_is_not_skipped`, `tar_gz_read_is_cancelled_on_both_sides_of_the_decoder`, `long_name_and_pax_data_are_read_only_up_to_the_cap`, `sparse_map_is_read_only_up_to_the_cap`, `pax_size_values`, `pax_last_record_of_a_key_counts`, `tar_pax_member_over_8_gib_is_read_completely` (ignored); it needs an 8.6 GB sparse file and was not run.

## I. Starting programs (open, edit, compare, execute, F1)

**I1. When opening, editing and comparing, no shell reads the
file names:** they are passed as single, absolute arguments, whatever
characters they contain (`diff` in the terminal runs via `/bin/sh`,
but gets the names as parameters `"$@"`).
Prevents: a file name such as `;rm -rf ~` or `-x` being read as a command or
option.
`tzw-ui/src/launch.rs:157-184`, `:357-378`, `:592-602`, `:632-634`, `:704-718`, `tzw-core/src/app/launch.rs:73-78`, `:98` –
Test: `names_with_spaces_and_dashes_stay_single_arguments`, `command_lines_are_split_without_a_shell`.

**I2. `diff` gets the files after `--`.**
`tzw-ui/src/launch.rs:763-767` – Test: `diff_in_terminal_is_the_last_resort`.

**I3. Every program is started with its absolute path, searched only
in the absolute `PATH` entries.** This holds for everything TZreeWin
itself starts: `/bin/sh` for X and Alt-X, terminal, editor,
comparison program (also `diff` in the terminal), “Open with”, PDF viewer
and programs started with O. Empty, `.` and relative entries in `PATH`
are skipped (an entry `~/…` is taken relative to the home folder); a program
that would only be found there counts as not
found (“No such file or directory”). A relative path with `/` (`./x`,
`bin/x`, `~/x`) in the configuration or in “Open with” is refused:
“a relative path is not started; give the full path”. Every started
program gets a cleaned `PATH` made of the absolute entries (if there are none:
`/usr/local/bin:/usr/bin:/bin`), also applications started via the
desktop (GIO).
Prevents: a program that TZreeWin itself starts being taken from the
currently displayed folder because it has the same name, not even from a
command line of X. (Desktop applications are looked up by GLib, see
“Limits”.)
`tzw-ui/src/launch.rs:113-208`, `:457-477`, `:763-767`, `tzw-ui/src/gtk/launcher.rs:84-93` –
Test: `programs_are_found_only_in_absolute_path_entries`, `programs_are_started_by_their_absolute_path`, `a_program_in_the_browsed_folder_is_not_started_through_a_relative_path_entry`, `started_programs_get_only_absolute_path_entries`, `diff_in_the_terminal_is_started_by_its_absolute_path`.

**I4. Opening or editing more than five tagged files only after a
prompt.**
`tzw-core/src/app/launch.rs:19-20`, `:94-122` – Test: `ctrl_takes_the_tagged_files_and_asks_above_five`.

**I5. X / Alt-X execute only a command line that was explicitly entered and
confirmed with Enter;** an empty line starts nothing with X (with
Alt-X it only opens a terminal), an offered executable file is put
in quotes.
`tzw-core/src/app/launch.rs:124-168` –
Test: `x_without_a_command_beeps_and_starts_nothing`, `x_in_a_file_window_offers_an_executable_file`.

**I6. F1 starts the PDF viewer without a shell;** only known viewers
get a jump target.
`tzw-ui/src/session.rs:509-547`, `tzw-ui/src/launch.rs:84-97` – Test: `f1_spawns_the_viewer_with_the_destination`, `unknown_viewer_has_no_jump`.

**I7. Opening (O, Ctrl-O) asks before it starts a program:** “Run
<Name>?  Yes  No”, with several tagged ones “Run <n> programs?  Yes  No”.
Only Y starts, N and Esc start nothing, every other key beeps and leaves
the question in place. A program is an executable file that begins with `#!`
or as an ELF binary (Linux) or Mach-O binary (macOS), and a file that the desktop would run
instead of displaying it: program types (desktop entries, scripts,
Windows programs, Java archives, AppImages) with an application other
than the text editor, and every file whose application is an interpreter or
launcher (Wine, Java, Mono, .NET, Python, Perl, shells, `gio`,
`xdg-open` and others, also via `env` or `flatpak run`). After Y the
file is looked at once more: a program starts itself, in the directory
of the file; every other file starts the application that the desktop
then has registered for it. Other files
of the same command open at once; the question fits into 80 columns
even with long names.
Prevents: a program or script starting by merely opening it.
`tzw-core/src/app/launch.rs:277-319`, `tzw-core/src/app/prompt.rs:157-158`, `tzw-ui/src/launch.rs:380-391`, `:393-455`, `:636-658`, `:784-807`, `tzw-ui/src/platform/programs.rs:6-26`, `:28-85`, `:95-121`, `tzw-ui/src/gtk/launcher.rs:36-65`, `:102-111`, `:84-93`, `tzw-ui/src/render/menu.rs:758-769` –
Test: `a_program_runs_only_after_y`, `several_programs_are_one_question_with_their_count`, `files_without_an_application_are_asked_for_after_the_run_question`, `programs_are_run_in_their_directory_after_y`, `n_or_esc_runs_nothing`, `tagged_files_open_and_the_programs_wait_for_one_question`, `a_file_the_desktop_would_run_is_asked_for_too`, `the_run_question_keeps_its_answers_visible_in_80_columns`, `applications_that_run_the_file_are_told_from_viewers`, `program_types_include_scripts_and_desktop_entries`.

**I8. A member of an archive is opened only as a read-only copy, and a
program asks first.** O and Alt-O give the application the copy from a
private folder of its own (K4), never the archive. The file name of the
copy is the single name of the member (never a path) and goes, like any
file, as one absolute argument to the application without a shell (I1).
The copy keeps its execute bits so that the question “Run
<Name>?  Yes  No” (I7) is asked; Ctrl-O is not allowed in an archive.
Prevents: a member name turning into a command line, and a program from an
archive starting without a question.
`tzw-core/src/app/extract.rs:594-640`, `tzw-ui/src/session.rs:937-944`, `tzw-core/src/app/archive_session.rs:174` –
Test: `o_in_an_archive_opens_a_private_copy`, `a_program_in_an_archive_is_asked_for_first`, `o_opens_a_copy_kept_until_the_archive_is_left`, `names_with_newlines_backslashes_and_bytes`.

## J. Reading and displaying

**J1. The viewer changes nothing, except in the hex editor (J6);** FIFOs do not block it, and a
file that another program truncates while it is being viewed leads to a
message instead of a crash.
`tzw-core/src/viewer/source.rs:1-41` (module description), `:72-83`, `:108-120`, `:300-309`, `tzw-sys/src/sigbus.rs:34-144` –
Test: `fifo_is_refused_without_blocking`, `file_truncated_underneath_does_not_crash`, `opening_more_maps_than_protected_slots_is_refused`.

**J2. Logging follows no links to folders** (they appear as
entries); F3 does not read through a folder that has become a link in the meantime.
`tzw-core/src/tree.rs:1580-1599`, `:951-961` –
Test: `d_symlink_loop_terminates`, `f3_never_reads_through_a_directory_that_became_a_link`.

**J3. An unreadable folder loses nothing:** files, tags
and subfolders that were known remain, the error is reported.
`tzw-core/src/tree.rs:147-162` (files), `:963-987` (subfolders), `:1259-1289` (a log that could not list a folder), `:1559-1569` –
Test: `f3_keeps_what_it_knows_of_a_directory_that_cannot_be_listed`, `a_log_result_does_not_empty_a_directory_that_cannot_be_listed`.

**J4. Searching in tagged files and content comparison open only without
blocking;** FIFOs and devices are left out.
`tzw-core/src/viewer/source.rs:300-309`, `tzw-core/src/compare.rs:269-281` –
Test: `fifo_and_missing_files_are_unreadable_not_blocking`, `content_with_zero_byte_files_leaves_out_fifos`.

**J5. Comparing (C, Alt-C) only sets tags, it removes none;** a
cancelled comparison tags nothing.
`tzw-core/src/compare.rs:397-471` – Test: `existing_tags_stay`, `esc_aborts_without_touching_tags`, `esc_after_the_first_file_leaves_the_tags_as_before`, `esc_while_the_second_branch_is_read_leaves_the_tags_as_before`.

**J6. The hex editor writes only the changed bytes, and only into the file
that was read.** `E` in Hex mode overwrites bytes in place; the size never
changes. Before writing, the path must still name the file that was read
(device, inode, type, size and modification time of the open read handle).
The write handle is opened through an `O_PATH` handle (so no FIFO or device
is opened), its state is compared with that of the read handle, and the bytes
to be replaced are read back and compared. Only each run of changed bytes is
written (nothing is created or truncated), then `fsync`. An archive listing,
an empty, replaced or changed file and anything that is not a regular file
are refused; the changes stay in the editor (“Not saved: …”).
Prevents: writing into a different, replaced or meanwhile changed file, and
growing or shortening the file.
`tzw-core/src/viewer/hexedit.rs:336-365`, `:613-725`, `tzw-core/src/viewer/source.rs:157-206`, `tzw-sys/src/write_open.rs:16-98` –
Test: `a_file_replaced_by_rename_is_refused_and_the_changes_kept`, `a_file_swapped_in_after_the_check_is_refused`, `a_fifo_swapped_in_after_the_check_is_not_opened`, `the_checked_handle_opens_no_fifo`, `a_rewrite_at_the_edited_offset_with_the_time_restored_is_refused`, `only_the_runs_of_changed_bytes_are_written`, `a_failed_flush_is_not_reported_as_success`, `an_archive_listing_is_not_editable`.

**J7. The hex editor is not allowed for a member of an archive,**
not even when the member is itself an archive and appears in another view
(A, D, H, J, W). Message “Edit: not available for a member of an archive”.
Prevents: writing into the private copy and the false impression of
changing the archive.
`tzw-core/src/viewer/hexedit.rs:342-344`, `tzw-core/src/app/archive.rs:387-396`, `tzw-core/src/viewer/mod.rs:328-338` –
Test: `v_refuses_to_edit_the_copy`, `a_nested_archive_stays_a_read_only_member_in_every_mode`.

## K. The program's own files

**K1. History, settings and colours are private (0600) and are replaced in
one step;** names that are not UTF-8 are not
stored.
`tzw-core/src/input.rs:28-46`, `tzw-ui/src/settings.rs:50-77`, `tzw-ui/src/colors.rs:253-285`, `tzw-ui/src/history.rs:63-76` (names that are not UTF-8) –
Test: `files_are_private_and_lossy_texts_are_not_stored`, `an_unwritable_store_is_reported_not_fatal`; both tests cover only the history: 0600 and the replacement in one step for settings and colours: no test.

**K2. The crash log follows no link and is created private (0600)**
(the permissions apply on creation; an already existing file
keeps its own).
`tzw-ui/src/crash.rs:23-46` – Test: `the_crash_log_is_appended_with_mode_0600`; that a link is refused: no test.

**K3. Archive listings for the viewer lie in a private temporary
folder (0700, file 0600) and are removed on closing.**
`tzw-core/src/app/archive.rs:412-500` – Test: `closing_the_listing_removes_the_temporary_file`, `view_on_an_archive_shows_its_listing_and_mode_keys_show_the_file` (the folder's 0700); the file's 0600: no test.

**K4. Copies of archive members (V, O) lie in a private folder (0700), are
read-only, bounded and removed.** Only regular, unencrypted files up to
256 MiB are copied, and only if the space reserve of H6 remains there. The
folder is made exclusively (an existing name, even a link, is never used)
under `$XDG_RUNTIME_DIR`, else in the temporary folder. The copy is removed
when the viewer closes (V), when the archive is left or the program ends (O),
and at once on failure or abort.
Prevents: readable or writable leftovers for other users, full disks and
copies that stay behind.
`tzw-core/src/app/extract.rs:523-590`, `:594-640`, `:119-123`, `tzw-core/src/app/archive.rs:425-474`, `tzw-core/src/app/archive_session.rs:428-469`, `tzw-ui/src/session.rs:693`, `tzw-core/src/app/viewer.rs:94-96` (the copy goes with the viewer) –
Test: `v_views_a_read_only_copy_that_goes_with_the_viewer`, `a_failed_view_removes_its_copy`, `o_opens_a_copy_kept_until_the_archive_is_left`, `the_end_of_the_program_removes_every_copy`, `members_over_the_size_cap_are_not_copied`, `private_directories_are_0700_and_fall_back_to_the_temp_dir`.

In total: 107 protections in 11 groups.

## Limits

What TZreeWin does not protect or does not preserve:

- **No trash.** Deleting, Prune and overwriting are final.
- **Copies do not preserve everything:** owner and group (the copy belongs
  to the user), extended attributes and ACLs, setuid/setgid bits,
  hard links (they become separate files), times of symbolic links. Whether
  holes in files (sparse files) are preserved depends on the
  file system. Copies are checked only by size, not by content.
  A Graft to another file system has the same limits. Moving
  and renaming within one file system preserve everything, as long as the
  file system can rename. If it has to copy (across a bind mount
  or without “rename without replacing” and without hard links, for example
  on some FUSE and network file systems), the same limits apply
  as for copying.
- **Copying and Mirror do not force the data onto the disk.** Moving
  by copying (B5), renaming by copying (D6), Graft (`syncfs`) and
  packing (`sync_all`) do; copying files, Mirror and unpacking
  do not, since the source remains there. After copying to a USB stick
  the stick must be unmounted properly before it is pulled out.
  Writing to the disk at the end of a move (“Writing to
  disk”) cannot be cancelled; the progress display also shows it for
  individual writing (FUSE, same file system).
- **Before Linux 5.8, `syncfs` reports no write errors.** The data are
  written, but an I/O error during write-back can go
  unnoticed; the source is then removed nevertheless. `syncfs`
  also writes the data of other programs on the same file system;
  if it fails on their data, all waiting sources are kept
  (on the safe side).
- **A short moment remains between the last check and the removal.**
  Deleting, moving and renaming check the file in the
  opened folder (B16, B17) and remove or rename it immediately
  afterwards. If another program replaces it at exactly that instant,
  the command hits the new file. The path to it is protected.
- **The check “changed since logging” looks only at device, inode, type,
  size and modification time.** A change of only the permissions or the
  owner does not count as a change;
  nor does a new file with the same size and the same modification time at the same
  inode. On vfat, exFAT, CIFS/SMB and FUSE (thus also ntfs-3g,
  sshfs, exfat-fuse) the file system invents the inode numbers; there
  a different inode number on the same device counts as the same file if type,
  size and modification time match. Modification times are compared to whole
  seconds if one side has no fractions of a second.
  Copying does not check the state; it takes the file as it is now.
- **`/proc` must be mounted.** Without `/proc/self/mountinfo` the mount
  list cannot be read, and every writing command except saving in the hex
  editor refuses (F2); changing
  attributes and dates also reaches the file via `/proc/self/fd`.
  On macOS, `getfsstat` is used instead and needs no `/proc` (if it fails, the list counts as unreadable, F2).
- **Packing reads its sources by path.** A folder on the way that
  has become a link in the meantime is followed; it is only read, nothing
  changed.
- **Whether opening starts a program is partly estimated.** Executable
  files (`#!`, ELF; on macOS `#!`, Mach-O) are recognised reliably. For other files the
  program type or a list of known interpreters and launchers decides (I7). An
  unknown interpreter that the desktop has registered as the application for a type
  that does not count as a program type is not recognised; the
  file then opens without a question. Conversely, O also asks for a program type
  when the application only displays it but is not the text editor.
  After Y the file is looked at once more; what the started
  application reads afterwards is no longer checked by TZreeWin.
- **X / Alt-X pass the line unchanged to `sh -c`.** Whatever is there
  is executed. The shell gets the cleaned `PATH` (I3); a
  shell in the terminal that reads its startup files can, however, set `PATH`
  differently again.
- **As root there are no additional locks.** Apart from the top of the
  tree, `/`, the home directory with everything above it, the mount points
  and branches that contain one, no directory is specially
  protected. `/`, the
  home directory and the directories above it are protected only against Prune and
  Graft; they can be renamed (except as tree root or
  mount point). Everything else is governed by the file permissions.
- **Prune deletes everything that lies in the branch on the disk when it is executed** –
  including files hidden by the filter or Ctrl-H and files that
  appeared after logging. The warning of the question names only parts
  that are not logged.
- **A cancelled or incomplete Graft to another
  file system** leaves the parts copied up to then at the destination; the
  source remains complete.
- **Desktop applications are started by GLib.** For opening, editing without
  a configured editor and for F1 with a PDF viewer other than
  Xreader or Evince,
  GLib looks up the program of the desktop entry. From GLib 2.76 it searches with the
  cleaned `PATH`; older versions use the `PATH` of TZreeWin
  itself. A relative entry is then resolved against the working folder (start directory)
  of TZreeWin; if that happens to be the displayed folder, a program
  of the same name can start from there.
- **After a hard abort** (system crash, `kill -9`,
  power failure) temporary files `.tzw-copy-<pid>-<n>`,
  `.tzw-<pid>-<n>.part` (also next to a new archive) and
  `<settings file>.tmp<pid>` as well as the private folders
  `tzreewin-<pid>-<n>` (archive listings, copies of members) can be left
  behind. They are not cleaned up automatically.
- **Copying does not check the free space beforehand.** A full destination leads
  to an error for the file, its partial copy is removed. The
  space reserve applies only when unpacking.
- **Archives:** RAR is not supported; encrypted ZIP members,
  links and special files are skipped, an encrypted 7z archive is refused
  as a whole; ZIP names with `\` remain
  one file name; sparse files in a TAR (old GNU `S`, pax
  `GNU.sparse.*`) are listed and skipped, never unpacked; not handled, and
  without a test: the sparse format of star (an expectation from the format
  description, no code line); a pax sparse file whose map in the pax header is
  over 1 MiB (“pax header too long”, the listing stops;
  `tzw-archive/src/tar.rs:31`); a pax `linkpath` record (ignored: the target
  of a hard link comes from the header or the GNU long link name, so a link
  with the header target a and `linkpath` b is unpacked with the content of
  a; `tzw-archive/src/tar.rs:200-212`, `:445-447`); `path` and `mtime` in a
  global pax header (ignored, GNU tar applies the path;
  `tzw-archive/src/tar.rs:402-413`); and a member of types 1 to 6 (links,
  devices, directories, FIFOs) that really carries data without a pax `size`
  (`tzw-archive/src/tar.rs:151-154`): the data is taken for the next header,
  usually an error, but if it starts with a block of zeros the members after
  it are missing without a message (GNU tar loses them too); when a
  TAR is written, times before 1970 become 1970-01-01
  (`tzw-archive/src/tar.rs:518-522`); in a newly written ZIP only the year of
  the DOS time is set to 1980 or 2107 (`tzw-archive/src/zip.rs:58-77`), and
  the extended time stamp reaches only from 1970 to 2106; an uncompressed TAR file cut off at a member boundary
  is not detected; unpacked files are not written with
  `fsync`.
- **Archive view:** An archive cannot occupy one side of the split screen;
  the split screen is parked while it is open. If another program changes
  the archive while it is open, the tree shows the old state until F3;
  a change since opening or F3 (device, inode, type, size,
  modification time of the file) makes unpacking refuse (H17); a change that
  leaves those unchanged (same size and time on the same inode) goes
  unnoticed, and within one job the second pass checks only name and kind,
  not contents. Archives inside archives cannot be
  opened as a tree (only viewed as a member). For 7z, TZreeWin matches a
  member through the address of its entry in the library's list; if a future
  version hands out its entries differently, unpacking fails with a message
  but writes nothing wrong. The copies of O are in the application's
  `watched` list; if their private folder lies in a logged tree, the file
  may appear there briefly. If the program is ended while V is making a copy,
  it stays until the aborted job has ended.
- **Network:** some read accesses to shares still run in the
  UI thread and can hang if a server no longer responds
  (see `docs/behaviour-notes.md`, section 2). Whether a share
  is busy is detected by the system only for open files, not for a
  program whose current folder lies there.
- **Date:** fractions of a second are lost when the time is set via the line;
  in the repeated hour at the end of daylight saving time the other point in time can be
  chosen; a time that the file system cannot store
  is truncated by the kernel without an error message.
- **Renaming that changes only upper/lower case** on a file system without
  that distinction (vfat) is reported as a conflict and not carried out.
- **Hex editor:** Saving changes a file under all its names (hard links);
  the other names show the old time in the tree until they are read again.
  Unsaved changes are lost without a question when the window is closed.
  Changes on rows that are no longer visible after the window became smaller
  are saved all the same. A short moment remains between the last check
  (reading back the bytes to be replaced) and the writing; what another
  program writes into the file in that moment is not noticed, and at the
  edited positions it is overwritten. There is no undo after saving.
- **The viewer** catches truncated files with a signal handler
  (unsafe code, `unsafe`); a file that is replaced by
  renaming while it is being viewed goes unnoticed.
- **macOS:** On macOS the protections are kept with the differences
  below. They come from reading the code (the `cfg(target_os = "macos")`
  modules of `tzw-sys` and `tzw-ui/src/platform`, and GLib's macOS code);
  the program itself ran on macOS for the author (an Intel and an Apple
  Silicon Mac), but the differences listed here were not tested there, and
  the Linux race tests are not compiled there.
  **B16:** folders are opened with `O_RDONLY | O_DIRECTORY` and, below the
  root, `O_NOFOLLOW` (there is no `O_PATH`; `tzw-sys/src/fd.rs:694`,
  `:732-743`); a folder that may only be entered but not read is refused.
  **G1, G2:** the target is held as the opened parent folder plus the entry
  name, and `fchmodat` / `utimensat` act on that name with
  `AT_SYMLINK_NOFOLLOW` (`tzw-sys/src/target.rs:119-246`); if the entry is
  renamed away and another file takes the name between the last check and
  the change, the change reaches the new file. The Linux race tests for this
  are not built on macOS (`tzw-sys/tests/target.rs:72`, `:102`, `:124`,
  `tzw-core/tests/target_race.rs:2`). **E9:** there is no `openat2`; Prune
  recognises another file system only by its device number
  (`tzw-sys/src/fd.rs:816-832`), as on Linux before 5.6: a bind mount of
  the same file system that appears only during the operation is not
  detected. **J1:** the SIGBUS backstop is compiled for macOS
  (`tzw-sys/src/sigbus.rs:20`), but its test runs on Linux only
  (`tzw-sys/tests/sigbus.rs:4`). The port's author reports that truncating a
  privately mapped file raises no `SIGBUS` on macOS and the viewer then
  shows zero bytes; no test here covers this. **J6:** the path is checked,
  then the file is opened by its path with `O_NONBLOCK | O_NOCTTY` (no
  `O_PATH` handle), and only then are device and inode compared with those
  that were checked; a replaced file is refused
  (`tzw-sys/src/write_open.rs:101-171`), but a device or FIFO swapped in at
  that moment is opened (never written to) before it is refused. **B4, B5,
  E13:** no-replace renames use `renameatx_np(RENAME_EXCL)` with the same
  fallbacks as on Linux (`tzw-sys/src/noreplace.rs:88-125`,
  `tzw-sys/src/at.rs:440-504`, `tzw-sys/src/fd.rs:787-814`). **B5, E14,
  D6:** where Linux uses `syncfs` (D6: where a folder refuses `fsync`),
  macOS calls `fcntl(F_FULLFSYNC)` on the destination folder
  (`tzw-sys/src/durable.rs:120-127`); that this flushes every earlier copy
  of the batch is not established, and a failure keeps the sources, as on
  Linux. **F2, F3:** the mount list comes from `getfsstat`
  (`tzw-sys/src/mounts.rs:41-95`); if that call fails, the list counts as
  unreadable and writing commands refuse (F2). Spaces in mount points and
  device names (an automounter entry such as `map auto_home` is typical on
  macOS) are encoded as `\040` (`:78-81`, `:97-99`) so that the parser can
  split the line at its spaces; the test `mountinfo_macos_format_with_spaces`
  feeds the parser a hand-written line of this form, it does not run
  `getfsstat` or the encoding itself. The
  identity contains the position in the list (`:84`), so unmounting one
  volume can make others count as changed and a command refuse (safe
  direction). There is no never-reused mount id (`:107-110`). **I7:** an
  executable file is recognised by its Mach-O or `#!` header
  (`tzw-ui/src/platform/programs.rs:13-26`). The rest of I7 does not carry
  over: the program types are Linux MIME names
  (`tzw-ui/src/platform/programs.rs:95-113`) compared with
  `g_content_type_is_a` (`tzw-ui/src/gtk/launcher.rs:36-42`), which on macOS
  asks `UTTypeConformsTo` (GLib `gio/gcontenttype-osx.m`) and so never
  matches a MIME name, and GLib's macOS application info has no command line
  (`gio/gosxappinfo.m`, `get_commandline` returns `NULL`), so the list of
  runners (`tzw-ui/src/platform/programs.rs:28-77`) holds Linux program names
  and the check falls back to the bundle's executable name
  (`tzw-ui/src/gtk/launcher.rs:44-49`). On macOS only the header check
  remains: a Java archive, or a `.command` file without `#!`, may open
  without the question “Run <Name>?”. **I3:** `launch` of GLib's macOS
  application info ignores the launch context (`gio/gosxappinfo.m`), so
  the cleaned `PATH` that `tzw-ui/src/gtk/launcher.rs:84-93` sets does not
  reach desktop applications there. (The GLib parts are read from GLib's
  source, current `main`; the version Homebrew installs may differ.) A
  command started in a terminal runs through Terminal.app only if no
  terminal is set (`terminal` in the configuration, `$TERMINAL`): the
  program writes the file `tzw-launch.command` in the user's temporary
  folder and opens it, so the application registered for `.command` files
  runs it (`tzw-ui/src/launch.rs:549-564`, `:612-628`); the name is fixed,
  the file is overwritten by the next such start and is not created
  exclusively, and if it cannot be written, Terminal opens in the folder
  without the command and without a message. **F1:** only Xreader and
  Evince get a jump target (`tzw-ui/src/launch.rs:84-97`), so with another
  viewer the manual opens at its beginning.
- **Tests with real mount points** (`dirops_mount`, 13 tests) do
  not run automatically; they need a user namespace:
  `unshare -rm cargo test -p tzw-core --test dirops_mount -- --ignored`.
  The other mount cases are tested with simulated mount lists.

## Test counts

Result of `cargo test --workspace` on Linux on 2026-12-31 (version 0.16.1, all passed):

| Crate | passed | ignored |
|---|---:|---:|
| `tzreewin` | 6 | 0 |
| `tzw-archive` | 76 | 1 |
| `tzw-core` | 1240 | 15 |
| `tzw-sys` | 52 | 0 |
| `tzw-ui` | 314 | 1 |
| **total** | **1688** | **17** |

Ignored are the 13 mount tests from “Limits”, 3 timing measurements with
200 000 files and 1 test that needs an 8.6 GB sparse file (H19). The 13 mount
tests ran on the same day with `unshare -rm` and all passed; the 3 timing
measurements and the 8.6 GB test were not run.

Result of `cargo test --workspace` on macOS (2026-12-23, version 0.15.0, all passed),
as reported by the macOS run (the author uses an Intel and an Apple Silicon
Mac; it is not recorded on which one it ran); it was not repeated or checked
here, and it has
no row for `tzw-sys` (the row counts differ from the Linux ones, partly
because Linux-only tests are not built on macOS):

| Crate | passed | ignored |
|---|---:|---:|
| `tzreewin` | 6 | 0 |
| `tzw-archive` | 51 | 0 |
| `tzw-core` | 1138 | 2 |
| `tzw-ui` | 296 | 1 |
| **total** | **1491** | **3** |

The 3 ignored tests are timing measurements. Linux-only tests (non-UTF-8
filenames on APFS, `O_PATH` race tests, `renameat2 RENAME_EXCHANGE`,
`SIGBUS`-on-truncation) are skipped with `#[cfg(target_os = "linux")]`;
macOS-specific tests have been added for Mach-O detection and Terminal.app.
