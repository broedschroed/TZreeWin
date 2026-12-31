# Schutzmaßnahmen von TZreeWin – Bestandsaufnahme

Stand: 31.12.2026, Version 0.16.1 (neuer Name beim Kopieren und Verschieben: A12, B18 bis B20).

Diese Liste ist die Quelle für den Abschnitt „Funktionssicherheit“ der
Projektwebseite. Sie entstand durch Durchsicht aller Stellen, die Dateien
anlegen, ändern, löschen, entpacken oder Programme starten, und von
`docs/behaviour-notes.md`. Jeder Eintrag ist am Code geprüft. Angegeben sind
die Fundstelle (`Datei:Zeile`, Pfade ab `crates/`) und der Test, der die
Maßnahme belegt, sonst „kein Test“. Tests, die mit `(ignoriert)` markiert
sind, brauchen echte Einhängepunkte und laufen nur von Hand in einem
Benutzer-Namensraum (siehe „Grenzen“).

Was hier nicht steht, ist nicht geschützt. Was nur teilweise geschützt ist,
steht unter „Grenzen“.

## A. Rückfragen, Bestätigung und veraltete Anzeigen

**A1. Löschen nur mit ausdrücklichem Y** (Prune: mit dem getippten Wort
„prune“, siehe E7). Enter allein bestätigt nicht, N und Esc
brechen ab; die Frage nennt Pfad bzw. Anzahl und Größe der markierten
Dateien und sagt „This cannot be undone“.
Verhindert: Löschen durch versehentlichen Tastendruck.
`tzw-core/src/app/fileops.rs:1352-1380`, `:1897-1931` –
Test: `delete_needs_a_confirmation`, `ctrl_delete_confirms_the_number_of_tagged_files`; dass Enter allein nicht bestätigt und der Wortlaut „This cannot be undone“: kein Test.

**A2. Ctrl-D fragt standardmäßig für jede Datei einzeln** (Y, N, A für alle
übrigen, Esc für nichts). Gelöscht wird erst nach der letzten Antwort.
Verhindert: Mitlöschen einer übersehenen markierten Datei.
`tzw-core/src/app/mod.rs:395`, `tzw-core/src/app/fileops.rs:2013-2066` –
Test: `ctrl_d_asks_for_each_file_by_default`, `yes_no_all_decide_which_files_are_deleted`, `esc_in_a_question_deletes_nothing`.

**A3. Befehle für markierte Dateien wirken nur auf angezeigte Dateien.**
Markierte Dateien, die der Filter oder Ctrl-H ausblendet, bleiben unberührt.
Verhindert: Löschen, Verschieben usw. von Dateien, die man nicht sieht.
`tzw-core/src/app/fileops.rs:961-982` –
Test: `ctrl_delete_never_includes_filter_hidden_tagged_files`, `commands_on_tagged_files_leave_hidden_ones_out`.

**A4. Eine offene Rückfrage gehört zu genau der Anzeige, aus der sie kam.**
Sie merkt sich den Strukturstand des Baums und die Namen der Dateien. Wird
inzwischen neu eingelesen oder ändert sich ein Name, wird der Befehl mit
„Directory list changed - operation cancelled“ abgebrochen, bei jedem
bestätigenden Schritt erneut geprüft.
Verhindert: dass eine Bestätigung auf eine andere Datei wirkt als die
gezeigte, weil sich die Liste darunter verschoben hat.
`tzw-core/src/app/fileops.rs:1047-1082`, `:1116-1136` –
Test: `stale_draft_is_refused_at_every_consuming_step`, `relog_during_delete_confirmation_cancels_via_install_log`, `a_relog_during_the_questions_cancels`, `a_graft_that_moves_an_approved_file_cancels_everything`.

**A5. Das Ersetzen-Menü ersetzt im Zweifel nichts.** Enter bedeutet „nein“:
vorhandene Ziele bleiben, die Dateien bleiben markiert und werden als
Konflikt gezählt.
Verhindert: Überschreiben durch bloßes Enter.
`tzw-core/src/app/fileops.rs:1857-1875` – Test: `replace_menu_choices`.

**A6. Ein fehlendes Ziel wird nur nach Rückfrage angelegt** („Make new
path?“).
Verhindert: Kopien in einen falsch getippten, neu entstehenden Ordner.
`tzw-core/src/app/fileops.rs:1668-1672` –
Test: `missing_destination_asks_to_make_the_new_path`, `esc_at_make_path_and_file_exists_changes_nothing`.

**A7. Beenden nur nach Rückfrage; laufende Aufträge werden sauber
abgebrochen.** Q oder das Schließen des Fensters bricht einen Auftrag ab,
die aktuelle Datei wird noch fertig gestellt bzw. ihre Teilkopie entfernt,
erst dann endet das Programm.
Verhindert: halb geschriebene Dateien durch Beenden.
`tzw-core/src/app/prompt.rs:509-515`, `tzw-ui/src/session.rs:671-695`, `:932-936`, `:1173-1186` –
Test: `q_quits_after_confirmation`, `quit_cancels_a_running_job`, `closing_the_window_during_an_operation_waits_for_it`.

**A8. Während eines Auftrags gelten nur Esc, Q und F1.**
Verhindert: neue Befehle auf einen Baum, der gerade geändert wird.
`tzw-core/src/app/fileops.rs:944-954`, `tzw-ui/src/session.rs:1089-1098` (Esc), `tzw-core/src/app/mod.rs:959-970` (F1 öffnet nur das Handbuch) –
Test: `busy_app_only_accepts_quit`, `progress_of_an_operation_appears_and_esc_cancels_it`, `running_job_is_job`.

**A9. Ein Fehler bei einer Datei bricht die übrigen nicht ab;** was nicht
erledigt wurde, bleibt markiert und wird gemeldet.
Verhindert: unklarer Zustand nach Teilfehlern.
`tzw-core/src/ops.rs:619-639` (die Schleife geht nach jedem Ergebnis außer einem Abbruch weiter), `:805-849` –
Test: `delete_removes_files_and_failed_ones_keep_their_tag`, `a_vanished_source_is_reported_and_the_operation_continues`, `finish_job_keeps_conflicts_tagged_and_reports`.

**A10. Interne Fehler beenden das Programm nicht.** Ein Programmfehler beim
Tastendruck, beim Abfragen eines Auftrags oder beim Zeichnen wird
abgefangen; Betrachter und Rückfrage werden geschlossen. Nach einem
Fehler bei Taste oder Abfrage wird der Baum neu eingelesen, wenn kein
Auftrag und kein Einlesen läuft. Beim Zeichnen bleibt der Baum
unverändert: es wird noch einmal gezeichnet, und scheitert das auch, steht
eine Fehlerzeile da. Bricht ein Auftrag intern ab, wird der Baum ebenfalls
neu eingelesen.
Verhindert: Weiterarbeiten auf einem inkonsistenten Zustand.
`tzw-ui/src/session.rs:587-669`, `:945-948` –
Test: `a_panicking_key_is_contained_and_the_state_is_reset`, `a_panicking_poll_is_contained`, `a_panicking_render_falls_back_to_an_error_grid`, `the_viewer_is_closed_after_a_panic`, `a_runner_panicking_midway_leaves_a_consistent_app_and_relogs`.

**A11. Der Datumsfilter rechnet in Ortszeit, und nach Mitternacht wirkt
keine Taste auf die Liste von gestern.** Datumsangaben im Filter
(`=2026-12-16`, `TODAY`, `TODAY-n`) vergleichen das Datum in der Ortszeit
des Rechners, für jede Datei mit ihrer eigenen Sommer- oder Winterzeit,
also dasselbe Datum, das die Dateiliste zeigt. Ein Filter mit `TODAY`
folgt dem Tageswechsel: Die Uhr der Oberfläche prüft jede Sekunde, ob sich
das Datum geändert hat (nicht während eines Auftrags oder einer offenen
Rückfrage), liest die Liste neu und meldet „New day: TODAY in
the filter is now …“, aber nur, wenn sich die Liste dadurch ändert (oder ein
Compare-Filter endet). Kommt der Tageswechsel erst mit einem Tastendruck
zur Geltung, wird jede Taste außer reinen Cursor- und Blätterbewegungen
verworfen (kein Markieren, kein Datei-Befehl auf der alten Liste); erst der
nächste Druck wirkt auf die neue Liste.
Verhindert: dass markierte Befehle (A3) auf Dateien wirken, die der Filter
gar nicht zeigen will, oder auf die Liste eines vergangenen Tages.
`tzw-core/src/filter.rs:112-131`, `:187`, `tzw-core/src/localtime.rs:37-60`, `tzw-core/src/app/mod.rs:820-859`, `:990-994`, `:1289-1308`, `tzw-ui/src/gtk/mod.rs:329-342` –
Test: `a_date_spec_matches_the_local_date`, `today_is_the_local_date`, `a_tag_key_after_midnight_does_not_act_on_yesterdays_list`, `ctrl_t_after_midnight_tags_nothing`, `cursor_movement_after_midnight_moves_on_the_new_list`, `the_clock_tick_follows_midnight`, `the_tick_waits_while_a_prompt_is_open`, `rebasing_today_groups_the_specs_anew`.

**A12. Die Frage nach dem neuen Namen ändert nichts auf der Platte.**
Kopieren und Verschieben fragen zuerst `Copy NAME as:` (bei getaggten Dateien
mit Maske `*.*`); erst danach folgt `To:`. Esc bricht den ganzen Befehl ab,
es bleibt kein Entwurf zurück. Eine ungültige Maske piept und zeigt den
Fehler in der Eingabezeile. Wer den vorbelegten Namen einer Datei mit
Nicht-UTF-8-Namen unverändert bestätigt, ändert nichts (die Datei wird nicht
unter der U+FFFD-Schreibweise angelegt). Beim Bestätigen wird geprüft, ob
die Dateiverweise noch stimmen; ist während der Eingabe neu eingelesen
worden, wird der Befehl abgebrochen.
Verhindert: Befehle auf einer veralteten Liste; einen Namen, den der
Benutzer nie getippt hat.
`tzw-core/src/app/fileops.rs:1166-1195`, `:1197-1273`, `:1072-1082` –
Test: `every_copy_and_move_key_asks_as_before_to`, `esc_at_as_prompt_cancels_everything`, `esc_at_as_leaves_no_draft_behind`, `invalid_mask_beeps_and_shows_error`, `non_utf8_name_confirmed_unchanged_keeps_its_raw_name`, `stale_draft_is_refused_at_every_consuming_step`.

## B. Kopieren und Verschieben

**B1. Nichts wird ohne gewählte Ersetzen-Regel überschrieben.** Ein
vorhandenes Ziel bleibt, die Quelle bleibt markiert und wird als Konflikt
gemeldet.
`tzw-core/src/ops.rs:1112-1127` –
Test: `ask_reports_conflicts_and_changes_nothing_for_them`, `existing_target_file_asks_to_replace`.

**B2. Kopien entstehen zuerst als temporäre Datei** (`.tzw-copy-<pid>-<n>`,
exklusiv angelegt, Rechte 0600) im Zielordner und bekommen ihren Namen erst,
wenn sie vollständig sind; bei jedem Fehler wird die temporäre Datei
entfernt.
Verhindert: halbe Dateien unter dem echten Namen; ein misslungenes
Überschreiben zerstört die alte Datei nicht.
`tzw-core/src/ops.rs:1303-1311`, `:1349-1370`, `:1413-1427` –
Test: `a_copy_never_exists_under_its_final_name_before_it_is_complete`, `failed_overwrite_keeps_the_existing_destination`.

**B3. Ohne Ersetzen wird der Name atomar und ohne Überschreiben vergeben**
(`renameat2` mit `RENAME_NOREPLACE`; wo das Dateisystem es nicht kann,
erst exklusiv belegen, dann umbenennen).
Verhindert: Überschreiben einer Datei, die zwischen Prüfung und Abschluss
entstanden ist.
`tzw-core/src/ops.rs:1391-1408` –
Test: `a_target_appearing_during_the_copy_is_never_replaced`.

**B4. Verschieben ohne Ersetzen ersetzt nie ein Ziel.** Erst `renameat2`
mit `RENAME_NOREPLACE` (atomar; Inode, Eigentümer und erweiterte Attribute
bleiben), wo das nicht geht harter Link und Entfernen, sonst Kopie wie in
B2/B3. Nur der erste Weg ist atomar, aber keiner ersetzt ein inzwischen
entstandenes Ziel. Inode, Eigentümer und erweiterte Attribute bleiben nur
bei den ersten beiden Wegen; die Kopie hat die Grenzen von Kopien (siehe
„Grenzen“).
`tzw-core/src/ops.rs:1154-1195`, `tzw-sys/src/fd.rs:539-559` (das Umbenennen, das Move benutzt, über Verzeichnis und Namen), `tzw-sys/src/noreplace.rs:44-48` –
Test: `a_target_appearing_during_a_move_is_never_replaced`, `a_target_appearing_before_the_atomic_rename_is_never_replaced`, `move_uses_atomic_noreplace_even_when_hard_links_are_refused`, `move_falls_back_to_hard_link_when_noreplace_is_unsupported`, `move_copies_when_neither_noreplace_nor_hard_link_work`, `noreplace_refuses_an_existing_target`.

**B5. Verschieben durch Kopieren (auf ein anderes Dateisystem, oder wo
weder `RENAME_NOREPLACE` noch harte Links gehen) entfernt die Quelle erst,
wenn die Kopie vollständig ist, ihre Größe stimmt und sie auf der Platte
steht – und nur, solange die Quelle noch die kopierte Datei ist.** Die
Kopien warten und werden gesammelt auf die Platte geschrieben: einmal
`syncfs` je Ziel-Dateisystem nach je 1000 Dateien oder 256 MiB und am Ende
des Auftrags, auch nach Esc (die fertigen Kopien werden noch abgeschlossen).
Die Fortschrittsanzeige (erste Menüzeile oder Wartebildschirm) zeigt dann
„Writing to disk: <Ordner> …“. Auf FUSE-Zielen
(ntfs-3g, sshfs, exfat-fuse), die `syncfs` nicht erreicht, und auf dem
Dateisystem der Quelle selbst wird jede Kopie einzeln mit `fsync` (Datei und
Ordner) geschrieben und ihre Quelle sofort entfernt; auch dann zeigt die
Fortschrittsanzeige „Writing to disk“. Vor dem Entfernen wird
die Quelle noch einmal angesehen (Gerät, Inode, Art, Größe, Änderungszeit,
bei nur einem Namen auch die Änderungszeit des Inodes); weicht sie ab,
bleibt sie mit „source changed after it was copied; kept“.
Scheitert das Schreiben auf die Platte, bleibt jede betroffene Quelle
markiert („source kept: the copy could not be written to the disk …“); eine
Kopie, die nichts ersetzt hat, wird wieder entfernt, eine, die eine Datei
ersetzt hat, bleibt und wird als möglicherweise unvollständig gemeldet.
Verhindert: Verlust der Quelle bei Lese-, Schreib- oder Platzfehler, auch
bei einem Fehler, der erst beim Zurückschreiben aus dem Cache auftritt,
oder bei Stromausfall bzw. Abziehen des Datenträgers direkt nach dem
Verschieben; Verlust einer Datei, die ein anderes Programm während des
Kopierens geändert hat.
`tzw-core/src/ops.rs:511-521`, `:626-634`, `:642-644`, `:647-652`, `:733-801`, `:852-875`, `:1196-1243`, `:1444-1450`, `tzw-core/src/durable.rs:68-89`, `:126-134`, `:200-264`, `tzw-sys/src/durable.rs:83-87`, `tzw-ui/src/session.rs:200-205` –
Test: `move_across_filesystems_keeps_the_source_when_the_copy_fails`, `move_across_filesystems_keeps_the_source_on_a_short_copy`, `move_across_filesystems_falls_back_to_copy_and_delete`, `move_across_filesystems_flushes_once_before_removing_the_sources`, `a_failed_flush_keeps_every_waiting_source_and_removes_new_copies`, `a_failed_flush_over_a_replaced_file_keeps_the_copy_and_says_so`, `the_flush_comes_when_the_batch_is_full`, `each_destination_file_system_is_flushed_once_and_fails_alone`, `a_waiting_source_that_changed_is_kept`, `a_fuse_destination_is_flushed_file_by_file_with_fsync`, `a_failed_fsync_on_fuse_keeps_the_source`, `a_copying_move_on_one_file_system_removes_each_source_at_once`, `without_directory_fsync_the_file_system_is_synced`, `a_cancelled_cross_device_move_still_finishes_the_copied_files`, `hard_links_moved_in_one_batch_are_all_removed_after_the_flush`, `a_move_shows_when_it_writes_to_the_disk`.

**B6. Eine Datei wird nie auf sich selbst kopiert oder verschoben.**
Verglichen werden Gerät und Inode, also auch über verlinkte Zielpfade und
harte Links; ein Link wird nie auf seine eigene Zieldatei kopiert. Kopieren
bietet dann eine nummerierte Kopie an, Verschieben verweigert.
Verhindert: das Leeren einer Datei durch Kopie auf sich selbst.
`tzw-core/src/ops.rs:1116-1121`, `:1245-1251`, `tzw-core/src/app/fileops.rs:1761-1796` –
Test: `copy_onto_itself_never_truncates_the_file`, `copy_onto_itself_through_a_symlinked_dest_is_detected`, `move_onto_itself_through_a_symlinked_dest_is_detected`, `a_hard_link_of_the_source_counts_as_the_same_file`, `a_symlink_is_never_copied_or_moved_onto_its_own_target`, `move_onto_itself_fails_and_keeps_the_file`, `copy_into_itself_offers_rename_seq_and_move_refuses`.

**B7. Ein Auftrag überschreibt nie, was er selbst geschrieben hat, und nie
eine seiner noch nicht bearbeiteten Quellen** (zwei gleichnamige Dateien in
einen flachen Zielordner; harte Links unter mehreren Namen).
`tzw-core/src/ops.rs:537-555`, `:700-705`, `:1128-1135` –
Test: `a_file_written_in_this_run_is_never_overwritten_by_the_same_run`, `a_pending_source_is_never_replaced_by_another_file_of_the_run`, `same_names_into_a_flat_dest_with_skip_skip_the_second`.

**B8. Ein Verzeichnis wird nie durch eine Datei ersetzt.**
`tzw-core/src/ops.rs:1136-1138` – Test: `an_existing_directory_is_never_replaced_by_a_file`.

**B9. Nur reguläre Dateien und Links werden kopiert.** FIFOs, Geräte und
Sockets werden vor dem Öffnen abgelehnt. Die Quelle wird einmal geöffnet
(`O_NOFOLLOW | O_NONBLOCK`) und muss noch dieselbe reguläre Datei sein
(Gerät und Inode); gelesen wird aus genau diesem Deskriptor.
Verhindert: Hängen an einer FIFO, endloses Lesen aus `/dev/zero` und das
Kopieren einer Datei, die vor Beginn der Kopie ausgetauscht wurde.
`tzw-core/src/ops.rs:1313-1316`, `:1328-1335`, `:1373-1389` –
Test: `special_files_are_not_copied`, `special_files_are_not_moved_across_filesystems`, `a_source_swapped_for_a_fifo_is_refused_without_hanging`, `a_source_replaced_by_another_file_is_not_copied_or_deleted`.

**B10. Kopien bekommen nie setuid- oder setgid-Bits.**
`tzw-core/src/ops.rs:1438` – Test: `copies_drop_setuid_and_setgid_bits` (prüft nur, wo setuid gesetzt werden kann).

**B11. Symbolische Links werden als Links kopiert**, nicht als Inhalt.
`tzw-core/src/ops.rs:1336-1347` – Test: `symlinks_are_copied_as_links`.

**B12. „Older“ und „Diff“ tauschen nie eine Datei gegen einen Link oder
umgekehrt** (deren Zeiten und Größen sind nicht vergleichbar).
`tzw-core/src/ops.rs:1280` – Test: `older_and_diff_do_not_exchange_a_link_and_a_file`.

**B13. Abbrechen mit Esc wirkt zwischen Dateien und alle 8 MiB innerhalb
einer Datei;** die angefangene Kopie wird entfernt, die Datei bleibt
markiert.
`tzw-core/src/ops.rs:352-367`, `:570-573`, `:1366-1369`, `:1435-1437` –
Test: `cancel_during_a_copy_removes_the_partial_file`, `cancel_mid_run_leaves_a_consistent_state`, `cancelled_job_message_and_tags`; der 8-MiB-Takt in der Funktion real_copy selbst: kein Test (der Test ersetzt den Kopierer).

**B14. Kopieren oder Verschieben mit Ordnerstruktur in den eigenen Quellzweig
wird verweigert, wenn die Dateien keine neuen Namen bekommen** (Vergleich der
aufgelösten Pfade). Ohne neue Namen (`*.*`) wird ein Ziel, das gleich dem
Quellzweig ist oder darin liegt, abgelehnt. Mit neuen Namen ist es erlaubt,
aber ein Ziel, das sein eigener Quellpfad ist, wird vor dem ersten Schreiben
abgelehnt („Cannot copy: PFAD is its own target“; diese Prüfung läuft nur,
wenn das Ziel im Quellzweig liegt); ein vorhandenes Ziel unter dem neuen
Namen bleibt ein Konflikt (B20). Die Dateiliste steht am Anfang fest, es
verschachtelt sich also nichts endlos.
Verhindert: endlose Verschachtelung; eine Datei, die von ihrer eigenen Kopie
überschrieben wird.
`tzw-core/src/ops.rs:254-255`, `:275-277`, `:413-451` –
Test: `dest_inside_source_is_rejected_and_nothing_changes`, `dest_equal_to_the_base_is_rejected`, `structure_copy_into_the_source_branch_gives_a_message`, `unchanged_names_into_the_source_stay_refused`, `alt_copy_into_the_source_without_new_names_is_still_refused`, `a_target_that_is_its_own_source_is_refused_before_anything_is_written`, `alt_copy_whose_target_is_its_own_source_says_so`, `the_message_of_a_target_that_is_its_own_source`, `an_existing_target_under_the_new_name_in_the_same_directory_is_a_conflict`, `a_symlinked_destination_into_the_source_is_judged_by_its_target`, `current_and_full_with_new_names_into_the_source_work`, `relative_with_new_names_into_a_subdirectory_of_the_base_works`, `alt_copy_with_a_mask_into_the_same_directory_is_allowed`.

**B15. Ein Ziel, das eine Datei oder ein toter Link ist, wird abgelehnt.**
`tzw-core/src/ops.rs:406-412` –
Test: `dest_that_is_a_file_is_rejected`, `destination_that_is_a_file_gives_a_message_and_keeps_the_tags`; der tote Link: kein Test.

**B16. Kopieren, Verschieben, Löschen und Umbenennen von Dateien erreichen
die Datei nur auf dem eingelesenen Weg.** Der Ordner der Datei wird von der
Wurzel ihres Laufwerks aus Ebene für Ebene geöffnet, ohne einem
symbolischen Link zu folgen (`O_PATH | O_DIRECTORY | O_NOFOLLOW`); die
Wurzel selbst darf ein Link sein, den hat der Benutzer gewählt. Alles
Weitere (Ansehen, Entfernen, Umbenennen) geschieht im geöffneten Ordner,
gleich was danach mit seinem Pfad passiert. Ist ein Ordner auf dem Weg
inzwischen ein Link, wird die Datei abgelehnt. Am Ziel gilt dasselbe für
die Unterordner, die Alt-Copy und Alt-Move anlegen; das getippte Ziel
selbst darf über einen Link führen.
Verhindert: dass ein Ordner, der nach dem Einlesen durch einen Link ersetzt
wurde, einen Befehl an einen anderen Ort umlenkt.
`tzw-core/src/listed.rs:1-18`, `:75-96`, `:120-153`, `tzw-core/src/listed.rs:56-72` (der Unterordner wird ohne Linkfolgen geöffnet), `tzw-sys/src/fd.rs:41-43`, `:72-94` (`O_PATH | O_DIRECTORY`, `O_NOFOLLOW`), `tzw-core/src/ops.rs:537-545`, `:575-582`, `:1105-1108` –
Test: `delete_never_reaches_through_a_directory_swapped_for_a_link`, `move_and_copy_never_reach_through_a_directory_swapped_for_a_link`, `rename_never_reaches_through_a_directory_swapped_for_a_link`, `showall_delete_never_reaches_through_a_swapped_directory`, `a_destination_subdirectory_that_is_a_link_is_not_followed`, `a_destination_chosen_through_a_link_is_followed`, `a_tree_whose_root_is_a_link_still_works`, `a_file_that_is_a_link_is_handled_as_the_link`, `files_on_a_mounted_drive_are_still_deleted` (ignoriert).

**B17. Löschen, Verschieben und Umbenennen lehnen eine Datei ab, die sich
seit dem Einlesen geändert hat.** Verglichen werden Gerät, Inode, Art,
Größe und Änderungszeit mit dem Stand der Anzeige; weicht etwas ab, bleibt
die Datei markiert und unberührt, mit „changed since it was logged, left
alone (F3 reads it again)“. Das gilt auch, wenn die Datei zwischen der
Einzelfrage von Ctrl-D und der Ausführung ersetzt wurde. Kopieren lehnt
nicht ab, es kopiert die Datei so, wie sie jetzt ist. Was TZreeWin selbst
umbenannt, verschoben oder neu datiert hat, gilt als eingelesen.
Verhindert: dass eine Datei gelöscht oder verschoben wird, die ein anderes
Programm nach dem Einlesen unter demselben Namen neu angelegt oder
umgeschrieben hat.
`tzw-core/src/durable.rs:91-101`, `:126-144`, `:176-185`, `tzw-core/src/ops.rs:1062-1070`, `:1099-1101`, `tzw-core/src/rename.rs:579-587`, `:671-689` (eine umbenannte Datei gilt als eingelesen), `tzw-core/src/newdate.rs:483-521` (ebenso eine neu datierte) –
Test: `a_replaced_file_is_neither_deleted_nor_moved_nor_renamed`, `a_rewritten_file_is_not_deleted`, `copy_takes_a_rewritten_file_as_it_is_now`, `unchanged_files_next_to_a_changed_one_are_still_handled`, `a_move_by_copy_checks_the_listing_too`, `a_file_replaced_before_the_per_file_answer_is_kept_and_stays_tagged`, `a_file_renamed_by_the_program_can_then_be_deleted`, `a_file_dated_by_the_program_can_then_be_moved`, `a_new_date_on_one_hard_link_updates_the_other_listed_name`, `a_listing_with_whole_second_times_still_matches`.

**B18. Ein neuer Zielname muss ein schlichter Dateiname sein.** Leer, `.`,
`..`, ein Name mit `/` oder mit einem NUL-Zeichen wird abgelehnt, ebenso eine
Namensliste, die nicht zu den Dateien passt. Die Prüfung steht in
`ops::validate`: Sie läuft, sobald das Ziel feststeht (Meldung z. B.
„Cannot copy: bad target name ..“), und noch einmal am Anfang des Auftrags;
vorher wird nichts geschrieben.
Verhindert: einen getippten Namen, der aus dem Zielverzeichnis hinausführt
oder auf das Verzeichnis selbst oder das darüber zeigt.
`tzw-core/src/ops.rs:263-268`, `:454-458`, `:462-471`, `:529-536`, `tzw-core/src/app/fileops.rs:1564-1594` –
Test: `bad_target_names_are_refused`, `target_names_length_mismatch_is_refused`, `more_names_than_items_are_refused`, `bad_target_names_are_refused_before_the_job`.

**B19. Bei neuen Namen bekommen zwei Dateien nie denselben Zielpfad; das
wird vor dem ersten Schreiben abgelehnt.** Die Meldung lautet „Cannot copy:
two files would get the same name (PFAD)“. Verglichen werden die
endgültigen Pfade (Ziel, Verzeichnisse der Pfadart, Name): Bei Alt-C und
Alt-M (Full, Current oder Relative) zählen nur gleiche Namen im selben
Verzeichnis (die Prüfung bei `To:` wird nach der Wahl der Pfadart
wiederholt). Steht eine Datei zweimal in der Liste, zählt der erste Name.
Ohne neue Namen (`*.*` unverändert) gibt es diese Prüfung nicht: Eine
zweite Datei desselben Namens findet die erste, in diesem Lauf geschriebene,
und bleibt bei Y oder N als Konflikt markiert (B7); bei D oder O ebenso,
wenn die Regel die vorhandene Datei ersetzen würde, sonst wird sie
übersprungen; bei R wird sie als `name(2).ext` abgelegt; bei V übersprungen.
Verhindert: dass eine Maske wie `x.*` über mehrere Dateien eine Datei
unbemerkt durch die andere ersetzt.
`tzw-core/src/ops.rs:460-486`, `tzw-core/src/app/fileops.rs:1564-1594` –
Test: `duplicate_target_names_are_refused_before_anything_is_written`, `duplicate_check_is_per_destination_directory`, `duplicate_names_refused_with_message`, `alt_copy_fixed_name_is_refused_when_two_files_of_one_directory_clash`, `alt_copy_mask_with_equal_names_in_two_directories_is_fine_for_full_paths`, `an_item_listed_twice_is_handled_once_with_its_first_name`, `items_outside_the_base_with_names_are_outside_base_not_duplicates`.

**B20. Ein vorhandenes Ziel unter dem neuen Namen bleibt unberührt.** Es
wird behandelt wie jedes andere: Die Quelle bleibt markiert und wird als
Konflikt gemeldet; die Ersetzungsregeln (Y, O, D, V, R) gelten für den neuen
Namen. Die Fragen „File exists“ und „Cannot copy … into itself“ nennen das
Ziel, nicht die Quelle. Kopieren unter neuem Namen in dasselbe Verzeichnis
ist erlaubt (kein Konflikt mit der Datei selbst). Ketten in einem Auftrag
(`a`→`b`, `b`→`c`) hängen von der Reihenfolge ab: Eine Quelle, die noch
nicht an der Reihe war, wird nie ersetzt, eine bereits bearbeitete schon.
`tzw-core/src/ops.rs:163-171`, `:1109-1144`, `tzw-core/src/app/fileops.rs:1761-1796` –
Test: `existing_target_under_new_name_is_a_conflict_and_untouched`, `replace_rules_apply_to_the_new_name`, `single_file_exists_prompt_names_new_target`, `a_hard_link_under_the_new_name_names_the_target`, `target_name_into_same_directory_is_allowed_for_copy`, `copy_into_own_directory_under_a_new_name_goes_straight_through`, `chains_a_to_b_and_b_to_c_in_one_directory_lose_nothing`.

## C. Löschen von Dateien

(Rückfragen siehe A1 bis A4; Weg und Stand der Datei siehe B16 und B17.)

**C1. Datei-Löschen entfernt nie ein Verzeichnis;** ein Link wird als Link
entfernt, sein Ziel bleibt.
`tzw-core/src/ops.rs:1062-1070`, `tzw-core/src/app/fileops.rs:1062-1068` – kein Test.

## D. Umbenennen von Dateien

**D1. Umbenennen überschreibt nie.** Ein vorhandenes Ziel ist ein Konflikt;
der Name wird atomar mit `RENAME_NOREPLACE` vergeben, sonst über harten
Link oder exklusive Kopie, die ebenfalls nie ersetzen. Schlägt nach dem
Link das Entfernen des alten Namens fehl, bleibt der einzige Name erhalten.
`tzw-core/src/rename.rs:579-669` –
Test: `existing_target_is_a_conflict_not_overwritten`, `a_target_appearing_before_the_atomic_rename_is_never_replaced`, `exclusive_copy_fallback_never_replaces_an_intruder`, `failed_unlink_after_link_keeps_the_only_link`, `rename_is_atomic_when_hard_links_are_refused`.

**D2. Ketten und Ringe verlieren nichts.** `a→b, b→c` funktioniert, weil
`a` wartet, bis `b` frei ist; Ringe (`a↔b`) und zwei Dateien auf denselben
Namen werden als Konflikt gemeldet.
`tzw-core/src/rename.rs:574-577`, `:797-817`, `:853-867` –
Test: `chain_a_to_b_and_b_to_c_loses_nothing`, `swap_cycle_is_reported_and_nothing_is_lost`, `two_files_to_the_same_name_second_conflicts`.

**D3. Ungültige Namen** (leer, mit `/` oder NUL, `.` und `..`) werden für
diese Datei abgelehnt, der Rest läuft weiter.
`tzw-core/src/rename.rs:529-539` –
Test: `invalid_new_names_fail_and_run_continues`, `dot_new_name_is_rejected`.

**D4. Vorschau mit Rückfrage je Datei** (F4 in der Umbenennen-Zeile): jede
Namensänderung `alt -> neu` wird einzeln bestätigt, vor dem ersten
Umbenennen.
`tzw-core/src/app/fileops.rs:2142-2172` – Test: `f4_previews_each_rename`.

**D5. Namen, die kein UTF-8 sind, bleiben Byte für Byte erhalten.**
`tzw-core/src/rename.rs:8-14`, `:81-110` –
Test: `find_replace_non_utf8_is_lossless`, `rename_mask_keeps_the_raw_bytes_of_a_non_utf8_name`.

**D6. Umbenennen durch Kopieren entfernt den alten Namen erst, wenn die
Kopie auf der Platte steht und die Datei noch die kopierte ist** (dieser
Weg wird nur genommen, wo das Dateisystem weder `RENAME_NOREPLACE` noch
harte Links kann). Die Kopie wird mit `fsync` geschrieben; scheitert das
oder hat sich die Datei während des Kopierens geändert, wird die Kopie
wieder entfernt und die Datei behält ihren alten Namen. Weg und Stand der
Datei vor dem Umbenennen: B16, B17.
`tzw-core/src/rename.rs:619-662` –
Test: `the_copy_fallback_flushes_before_the_old_name_is_removed`, `a_failed_flush_keeps_the_old_name_and_removes_the_copy`, `a_file_changed_while_it_was_copied_keeps_its_old_name`, `renames_without_a_copy_do_not_flush`.

## E. Verzeichnisbefehle (Anlegen, Umbenennen, Löschen, Prune, Graft, Mirror)

**E1. Verzeichnisbefehle arbeiten über Verzeichnis-Deskriptoren und folgen
unterhalb der Baumwurzel keinem symbolischen Link.**
Verhindert: dass ein inzwischen durch einen Link ersetzter Ordner die
Aktion an einen anderen Ort umlenkt.
`tzw-core/src/dirops/mod.rs:394-409`, `tzw-sys/src/fd.rs:72-94` –
Test: `make_does_not_go_through_a_symlink`, `delete_of_a_directory_replaced_by_a_symlink_is_refused`, `neither_a_symlink`.

**E2. Die Rückfrage ist an das Verzeichnis gebunden** (Baum-ID, Name, Gerät
und Inode) und wird beim Bestätigen und beim Ausführen erneut geprüft.
`tzw-core/src/dirops/mod.rs:266-272`, `:411-431`, `tzw-core/src/app/dirops.rs:468-481`, `:497-500` (beim Bestätigen geprüft) –
Test: `a_tree_change_behind_an_open_prompt_is_refused`, `another_directory_of_the_same_name_on_disk_is_refused`, `a_relog_while_a_prompt_is_open_cancels_it`.

**E3. Anlegen nimmt nur Ebenen unterhalb des aktuellen Ordners**, keine
absoluten Pfade, kein `..`; ein vorhandener Name bleibt unverändert.
`tzw-core/src/dirops/mod.rs:82-100`, `:433-444` –
Test: `make_refuses_absolute_parent_and_empty_names`, `make_of_an_existing_name_changes_nothing`.

**E4. Umbenennen nimmt nur einen schlichten Namen und ersetzt nichts**
(`RENAME_NOREPLACE`; wo das Dateisystem es nicht kann, wird vorher
geprüft, dann könnte nur ein in diesem Augenblick entstandener leerer
Ordner ersetzt werden).
`tzw-core/src/dirops/mod.rs:102-109`, `:446-451`, `tzw-sys/src/fd.rs:148-182` –
Test: `rename_refuses_bad_names_and_never_replaces`, `rename_does_not_replace_a_directory_that_appeared_after_the_prompt`.

**E5. Löschen (D) entfernt nur leere Verzeichnisse;** ob leer, wird auf der
Platte geprüft, nicht in der Anzeige, und `rmdir` scheitert ohnehin an
einem nicht leeren Ordner.
`tzw-core/src/app/dirops.rs:166-186`, `tzw-core/src/dirops/mod.rs:453-462` –
Test: `delete_of_a_non_empty_directory_beeps_and_names_prune`, `delete_judges_emptiness_by_the_disk_not_the_tree`.

**E6. Die Wurzel des Baums wird nie umbenannt, gelöscht, beschnitten oder
verschoben.**
`tzw-core/src/app/dirops.rs:113-120`, `:150`, `:167`, `:189`, `:230` –
Test: `rename_of_the_tree_root_is_refused`, `delete_is_cancelled_by_n_and_esc_and_refused_for_the_root`, `graft_refuses_itself_its_parent_an_existing_name_and_the_root`.

**E7. Prune (Alt-P) verlangt das getippte Wort „prune“** (Groß- und
Kleinschreibung egal); alles andere bricht ab. Die Frage zeigt den vollen Pfad und warnt, wenn Teile des Zweigs
nicht eingelesen und damit nicht sichtbar sind.
`tzw-core/src/app/dirops.rs:188-217`, `tzw-core/src/app/prompt.rs:235-243`, `tzw-ui/src/render/menu.rs:425-441` (die Warnung) –
Test: `prune_deletes_the_branch_after_the_word`, `prune_is_cancelled_by_anything_else`, `prune_prompt_names_the_path_and_warns_about_unlogged_parts`.

**E8. `/`, das Home-Verzeichnis und jedes Verzeichnis darüber werden nie
beschnitten oder verschoben** – geprüft im Dialog und noch einmal im
Auftrag, nach Gerät und Inode (andere Schreibweisen helfen nicht).
`tzw-core/src/dirops/mod.rs:116-138`, `tzw-core/src/dirops/prune.rs:21-25`, `tzw-core/src/dirops/transfer.rs:334-336`, `tzw-core/src/app/dirops.rs:196-199`, `:236-239` (die Rückfrage) –
Test: `prune_refuses_the_root_the_home_directory_and_its_ancestors`, `the_operation_itself_refuses_the_home_directory_too`, `the_protected_list_is_checked_against_the_identity_too`, `graft_refuses_the_home_directory_and_its_ancestors`.

**E9. Prune entfernt Eintrag für Eintrag**, betritt nur das Verzeichnis,
das es gerade geprüft hat, entfernt Links als Links und betritt nie ein
anderes Dateisystem (`openat2` mit `RESOLVE_NO_XDEV`, auch keinen
Bind-Mount; ein btrfs-Subvolume mit eigener Gerätenummer ebenso wenig).
Auf Kernen ohne `openat2` (vor Linux 5.6) werden nur die Gerätenummern
verglichen; ein Bind-Mount desselben Dateisystems, der erst während des
Auftrags entsteht, wird dann nicht erkannt (frühere erkennt die
Mount-Liste beim Start, F1; was sich seit der Rückfrage geändert hat, F2).
Verhindert: Löschen jenseits des gezeigten Zweigs, auf eingehängten
Datenträgern oder über Links.
`tzw-core/src/dirops/prune.rs:45-84`, `tzw-sys/src/fd.rs:184-242` –
Test: `prune_removes_links_and_never_what_they_point_to`, `a_directory_swapped_for_a_symlink_during_the_walk_is_not_entered`, `a_directory_swapped_for_another_one_during_the_walk_is_left`, `a_mounted_file_system_is_not_entered`, `another_device_is_not_entered_even_without_a_mount`, `prune_does_not_enter_a_bind_mount` (ignoriert); der Bind-Mount steht dort schon in der Mount-Liste und wird von F1 vor dem Gang abgelehnt; `RESOLVE_NO_XDEV` bei einem erst während des Laufs entstandenen: kein Test.

**E10. Was tiefer als 256 Ebenen liegt, bleibt mit Meldung unberührt;**
der Rest des Zweigs wird bearbeitet (ein Graft auf ein anderes
Dateisystem behält dann die ganze Quelle).
`tzw-core/src/dirops/prune.rs:14-19`, `:45-48`, `tzw-core/src/dirops/transfer.rs:111-114` – Test: `a_very_deep_branch_is_reported_not_crashed_on`.

**E11. Graft und Mirror erkennen ein Ziel innerhalb der Quelle nach Gerät
und Inode**, auch über Links und Bind-Mounts, und prüfen jedes geöffnete
Verzeichnis.
`tzw-core/src/dirops/transfer.rs:279-301`, `:340-351`, `:386-391`, `:552-569`, `:183-197` (jedes geöffnete Verzeichnis) –
Test: `graft_refuses_itself_its_parent_an_existing_name_and_the_root`, `a_destination_inside_the_source_is_refused`, `the_operation_itself_creates_nothing_inside_the_source`, `a_destination_that_is_a_bind_mount_of_the_branch_is_refused` (ignoriert).

**E12. Ein Ziel mit `..` hinter einer noch nicht vorhandenen Ebene wird
abgelehnt**, bevor etwas angelegt wird.
`tzw-core/src/dirops/mod.rs:140-157` –
Test: `dot_dot_after_a_missing_level_is_refused_and_nothing_is_made` (Graft und Mirror).

**E13. Graft ersetzt nie ein vorhandenes Ziel** (`RENAME_NOREPLACE`; ohne
Unterstützung dafür gilt dieselbe Einschränkung wie bei E4).
`tzw-core/src/dirops/transfer.rs:352-362` –
Test: `graft_does_not_replace_what_appeared_after_the_prompt` (trifft die Prüfung davor, `tzw-core/src/dirops/transfer.rs:355`; `RENAME_NOREPLACE` selbst gegen ein Ziel, das erst danach erscheint: kein Test).

**E14. Graft auf ein anderes Dateisystem löscht erst, wenn alles kopiert,
am Ziel geprüft (Art und Größe jedes Eintrags) und mit `syncfs` auf die
Platte geschrieben ist** – und dann nur, was es selbst kopiert hat, jede
Datei nur, wenn sie seitdem unverändert ist (Inode, Größe, Zeiten). Es
löscht nie rekursiv. Ist die Kopie unvollständig, bleibt die ganze Quelle.
`tzw-core/src/dirops/transfer.rs:375-519` –
Test: `an_abort_keeps_the_whole_source_and_leaves_no_partial_file`, `a_damaged_copy_keeps_the_whole_source`, `what_changed_or_appeared_after_it_was_copied_is_not_deleted`, `a_special_file_keeps_the_whole_source`, `an_unreadable_file_keeps_the_whole_source`, `a_directory_swapped_for_a_symlink_is_neither_copied_nor_deleted`, `a_copying_graft_does_not_enter_a_bind_mount_and_keeps_the_source` (ignoriert); der Bind-Mount wird dort schon von der Mount-Prüfung abgelehnt; dass auf die Platte geschrieben wird (syncfs, `tzw-core/src/dirops/transfer.rs:412`): kein Test.

**E15. Mirror schreibt nie in die Quelle:** keine Quelldatei wird ersetzt,
ein Link nie über seine Zieldatei, Datei und Verzeichnis werden nie
getauscht, Datei und Link nur unter „Always“, harte Links der Quelle bleiben
unberührt.
`tzw-core/src/dirops/transfer.rs:165-276` –
Test: `a_file_of_the_source_is_never_replaced`, `a_link_never_replaces_the_file_it_points_to`, `links_are_copied_as_links_and_never_written_through`, `a_file_and_a_directory_are_never_exchanged`, `a_file_and_a_link_are_only_exchanged_under_always`, `a_hard_link_to_a_source_file_is_left_alone`.

**E16. Mirror kopiert nur, was eingelesen ist, und sagt das in der
Frage;** weicht die Platte von der Anzeige ab (Datei statt Ordner), wird der
Eintrag nicht kopiert, sondern gemeldet. Einhängepunkte im Zweig werden
ausgelassen.
`tzw-core/src/dirops/transfer.rs:75-99`, `:139-144`, `tzw-core/src/app/dirops.rs:261-262`, `tzw-core/src/app/prompt.rs:244-253` („not fully logged“ in der Frage) –
Test: `only_logged_directories_are_copied_and_the_prompt_says_so`, `mirror_does_not_copy_across_a_mount_point`; dass ein abweichender Eintrag auf der Platte gemeldet statt kopiert wird: kein Test.

**E17. Abbrechen hinterlässt bei Graft und Mirror keine Teildatei und einen
Baum, der der Platte entspricht.**
`tzw-core/src/dirops/mod.rs:318-354` (der Baum wird neu eingelesen), `tzw-core/src/ops.rs:1364-1370` (keine Teildatei) –
Test: `an_abort_leaves_no_partial_file_and_a_true_tree`, `a_partial_prune_leaves_a_true_tree_and_the_other_tags` (das ist ein Prune mit einem Fehler, kein Abbruch und kein Graft oder Mirror).

## F. Einhängepunkte, Laufwerke und Netzwerk

**F1. Ein Einhängepunkt wird nie umbenannt, gelöscht, beschnitten oder
verschoben; ein Zweig, der einen enthält, wird nie umbenannt, beschnitten
oder verschoben.** Die Mount-Liste wird vorher neu gelesen.
`tzw-core/src/dirops/mod.rs:165-197`, `tzw-core/src/app/dirops.rs:100-111` –
Test: `mount_points_are_never_renamed_deleted_pruned_or_grafted`, `a_branch_holding_a_mount_point_is_not_pruned_or_grafted`, `a_directory_holding_a_mount_point_is_not_renamed`, `a_mount_appearing_later_is_honoured_before_a_prune`, `a_mounted_directory_itself_is_neither_pruned_nor_grafted` (ignoriert).

**F2. Jeder schreibende Auftrag liest die Mount-Liste beim Start neu** und
tut nichts, wenn sich an, über oder unter seinen Quellen oder seinem Ziel
ein Einhängepunkt geändert hat (Löschen, Kopieren, Verschieben, Umbenennen,
Rechte, Datum, Packen, Entpacken, Verzeichnisbefehle). Lässt sich die Liste
nicht lesen (kein `/proc`), tut er ebenfalls nichts: eine unlesbare Liste
gilt nicht als leere.
Verhindert: Löschen auf einem Datenträger, der nach der Frage dort
eingehängt wurde.
`tzw-core/src/app/fileops.rs:343-362`, `tzw-core/src/dirops/mod.rs:252-265`, `tzw-core/src/tree.rs:772-791`, `tzw-core/src/mounts.rs:192-209`, `:211-223`, `:413-420` –
Test: `delete_confirmed_after_another_filesystem_was_mounted_deletes_nothing`, `a_mount_swapped_between_the_question_and_the_work_stops_the_work`, `a_copy_is_refused_while_the_mount_list_cannot_be_read`, `a_delete_is_refused_while_the_mount_list_cannot_be_read`, `a_mount_list_that_stops_being_readable_refuses_the_next_command`, `every_writing_request_is_refused_while_the_mount_list_cannot_be_read`, `delete_after_a_filesystem_was_mounted_over_the_directory_deletes_nothing` (ignoriert), `delete_after_another_filesystem_replaced_the_mount_deletes_nothing` (ignoriert), `copy_after_a_filesystem_was_mounted_over_the_destination_copies_nothing` (ignoriert), `without_proc_a_copy_is_refused_because_the_mount_list_cannot_be_read` (ignoriert).

**F3. Ein Einhängepunkt wird an seiner Identität erkannt** (Mount-ID,
Gerät, Verzeichnis, Dateisystemtyp und, ab Linux 6.8, die nie wieder
vergebene Mount-ID; diese wird bei Netzwerk- und FUSE-Dateisystemen nicht
abgefragt), so dass ein anderes Dateisystem am selben Ort nicht für das
alte gehalten wird.
`tzw-core/src/mounts.rs:132-149`, `:211-223`, `:432-459`, `:461-471`, `tzw-sys/src/mounts.rs:15-33` –
Test: `another_filesystem_at_the_same_mount_point_drops_its_drive`, `a_new_filesystem_of_the_same_kind_at_the_same_place_is_told_apart` (ignoriert).

**F4. Kein Verzeichnis ist zweimal im Speicher.** Jeder Einhängepunkt ist
eine Grenze; sein Inhalt wird nur von seinem eigenen Laufwerk gelesen,
verlinkte Pfade werden aufgelöst.
Verhindert: dass derselbe Pfad doppelt erscheint und doppelt markiert und
geändert wird. (Harte Links und ein Bind-Mount, dessen Quelle als weiteres
Laufwerk eingelesen ist, zeigen dieselbe Datei aber unter zwei Pfaden.)
`tzw-core/src/tree.rs:685-700`, `:805-832`, `:1507-1509` –
Test: `a_mount_point_is_a_door_whose_content_is_never_read`, `mounts_appearing_and_vanishing_never_put_a_directory_in_two_drives`, `a_symlinked_path_is_no_second_copy`.

**F5. Ändert sich ein Einhängepunkt, wird alles verworfen, was dort
gelesen wurde, auch Markierungen;** ein Einlese-Ergebnis, während dessen
sich ein Mount änderte, wird nicht übernommen.
`tzw-core/src/tree.rs:714-764`, `tzw-core/src/app/mod.rs:475-501` –
Test: `a_swapped_mount_releases_the_drive_shown_and_says_so`, `a_log_that_ran_while_its_mount_changed_is_discarded`, `a_filesystem_mounted_above_the_drive_drops_what_was_read` (ignoriert), `a_log_that_read_the_directory_before_a_mount_is_not_installed` (ignoriert).

**F6. Alt-R fragt, bevor ein Laufwerk mit markierten Dateien freigegeben
wird.**
`tzw-core/src/app/drives.rs:659-694` – Test: `alt_r_releases_the_current_drive_and_asks_if_files_are_tagged`.

**F7. Aushängen nur nach Rückfrage, nie erzwungen, und nur, wenn kein
anderes Laufwerk auf demselben Datenträger liegt;** ein belegter Datenträger
bleibt eingehängt, mit Meldung.
`tzw-core/src/app/drives.rs:680-687`, `:696-761`, `:535-537`, `tzw-ui/src/gtk/volumes.rs:271-304` –
Test: `alt_r_on_a_share_asks_whether_to_unmount`, `alt_r_does_not_unmount_what_another_drive_lies_on`, `alt_r_unmounts_through_the_service_and_reports_busy`.

**F8. Eingehängt wird als Benutzer über GIO/GVfs**, wie im Dateimanager;
nichts als root, nichts in `/etc/fstab`; nur `smb://` und `sftp://`.
`tzw-ui/src/gtk/volumes.rs:186-255`, `tzw-core/src/volumes.rs:35-52` –
Test: `a_volume_that_is_not_mounted_is_mounted_then_logged`, `an_address_is_mounted_and_its_password_is_kept_nowhere`, `what_is_no_address_or_cannot_be_mounted`.

**F9. Ein in die Adresse getipptes Passwort wird nur an die erste
Passwortfrage gegeben und nach Enter nirgends gespeichert oder angezeigt**
(Verlauf, Einstellungen, Meldungen, Kopfzeilen; beim Tippen steht es in
der Zeile).
`tzw-core/src/volumes.rs:59-71`, `:90-109`, `:132-141`, `tzw-core/src/app/drives.rs:446-458`, `tzw-ui/src/gtk/volumes.rs:311-343` –
Test: `an_address_is_mounted_and_its_password_is_kept_nowhere`, `a_password_with_a_slash_is_kept_nowhere_and_a_mistyped_one_hidden`, `passwords_with_separators_never_survive`, `addresses_are_parsed_and_shown_without_password`; dass das Passwort nur der ersten Passwortfrage gegeben wird (prefill in der GTK-Schicht): kein Test.

## G. Rechte (A) und Datum (N)

**G1. Rechte ändern folgt keinem Link.** Das Ziel wird Ebene für Ebene mit
`O_NOFOLLOW` geöffnet, muss noch dieselbe Datei sein (bei Dateien Gerät
und Inode aus der Anzeige, bei Ordnern wie bei der Frage) und wird über
genau diesen Deskriptor geändert; Links
werden übersprungen; keine Rekursion in Unterordner.
Verhindert: Rechteänderung an einer fremden Datei, auf die ein Link zeigt
oder die inzwischen an die Stelle getreten ist.
`tzw-core/src/chmod.rs:176-234`, `:200-218`, `tzw-sys/src/target.rs:32-48`, `:79-83` –
Test: `a_on_a_link_is_refused_and_its_target_left_alone`, `a_file_swapped_for_a_link_after_the_prompt_is_not_followed`, `a_directory_on_the_way_swapped_for_a_link_is_not_followed`, `another_file_of_the_same_name_is_not_changed`, `ctrl_a_changes_the_tagged_files_and_skips_links`, `attributes_of_a_file_replaced_since_the_listing_are_left_alone`, `a_file_swapped_in_between_the_check_and_the_change_keeps_its_mode`.

**G2. Datum ändern nach demselben Prinzip:** kein Link wird gefolgt oder
geändert, das Ziel muss dieselbe Datei sein.
`tzw-core/src/newdate.rs:434-481`, `tzw-sys/src/target.rs:85-102` –
Test: `a_symbolic_link_is_skipped_with_the_reason`, `a_target_not_identified_at_the_start_says_so`, `a_vanished_file_is_reported_and_the_run_goes_on`, `the_date_of_a_file_replaced_since_the_listing_is_left_alone`, `a_file_swapped_in_between_the_check_and_the_change_keeps_its_date`.

**G3. Enter auf der unveränderten Zeit ändert nichts** (die Zeile kann
Sekundenbruchteile nicht zeigen und würde sie sonst löschen).
`tzw-core/src/app/newdate.rs:281-298`, `:315`, `:326-329` – Test: `enter_on_the_unchanged_time_changes_nothing`.

**G4. Eine nicht darstellbare Zeit ist ein Fehler nur für diese Datei.**
`tzw-core/src/newdate.rs:428-430`, `:449-453`, `tzw-sys/src/target.rs:104-116` – Test: `an_overflow_is_an_error_for_that_file_only`.

## H. Archive (Packen, Entpacken, Ansehen)

**H1. Jeder Name im Archiv wird geprüft.** Leere Namen, NUL, absolute Pfade,
Laufwerksangaben (`C:`), jedes `..` (auch mit `\` als Trenner), Namen über
4096 Bytes oder 128 Ebenen beenden das Entpacken; bei allen Formaten
vor dem ersten geschriebenen Byte (bei TAR liest das Programm dafür das
ganze Archiv einmal vorab, siehe H14). In der Archivansicht werden solche Mitglieder
stattdessen übersprungen und gezählt (H14).
Verhindert: Schreiben außerhalb des Zielordners („Zip Slip“).
`tzw-archive/src/safe.rs:23-88`, `tzw-archive/src/lib.rs:1100-1125` –
Test: `safe_member_path_rules`, `tar_unsafe_names_are_refused`, `zip_unsafe_names_are_refused_before_anything_is_written`, `sevenz_unsafe_names_are_refused`, `overlong_and_too_deep_names_are_refused_everywhere`.

**H2. Symbolische Links, Geräte und FIFOs aus Archiven werden nie
erzeugt;** ein harter Link nur als Kopie einer Datei, die in demselben Lauf
entpackt wurde.
Verhindert: dass ein Link im Archiv spätere Dateien nach außen umlenkt.
`tzw-archive/src/safe.rs:272-353` –
Test: `zip_symlink_member_is_not_created`, `tar_symlink_escape_is_neutralised`, `tar_hard_links_become_copies_of_extracted_members`.

**H3. Ein Link, der im Zielordner schon liegt, wird nie gefolgt:** jede
Ebene wird mit `openat(O_NOFOLLOW | O_DIRECTORY)` betreten.
`tzw-sys/src/at.rs:30-57`, `tzw-archive/src/safe.rs:197-215` – Test: `existing_symlink_in_dest_is_not_followed`.

**H4. Entpackte Dateien entstehen als temporäre Datei** (`O_CREAT | O_EXCL
| O_NOFOLLOW`) und bekommen ihren Namen ohne Überschreiben, außer die
gewählte Regel will es; ein abgebrochenes Mitglied hinterlässt nichts.
`tzw-archive/src/safe.rs:359-483`, `:523-536`, `tzw-sys/src/at.rs:100-118` –
Test: `cancel_inside_a_large_file_leaves_nothing_partial`, `conflict_policies`.

**H5. Keine setuid-, setgid- oder Sticky-Bits aus Archiven;** die umask
gilt, Ordner entstehen mit 0755.
`tzw-archive/src/safe.rs:210`, `tzw-sys/src/at.rs:112` –
Test: `setuid_bits_are_stripped`; dass die Umask gilt und Ordner 0755 bekommen: kein Test.

**H6. Entpacken lässt Platz übrig.** Es stoppt mit Meldung, bevor der freie
Platz unter min(max(5 %, 1 GiB), 10 %) des Dateisystems fällt oder die
freien Inodes unter max(5 %, 10 000); jede Datei kostet mindestens einen
Block.
Verhindert: volle Systemplatte, Dekompressionsbomben.
`tzw-archive/src/lib.rs:399-444`, `tzw-archive/src/safe.rs:217-238`, `:503-506` –
Test: `free_space_headroom`, `inode_budget_is_kept`, `size_cap_stops_a_bomb_without_partial_file`, `empty_files_and_directories_are_charged_a_block`, `the_destination_file_system_sets_the_budget`, `tar_pax_size_counts_against_the_size_cap`.

**H7. Speicher, Einträge und Zeit sind begrenzt:** Decoder-Speicher 512 MiB,
höchstens 2 Mio. Einträge, Archivlisten im Betrachter mit 2 s, 100 000
Einträgen und 16 MiB; kein Puffer wird nach einer Größenangabe aus dem
Archiv bemessen.
`tzw-archive/src/lib.rs:89-110`, `tzw-archive/src/tar.rs:31`, `:106-113`, `:254-258`, `tzw-core/src/app/archive.rs:84`, `:525-661` –
Test: `listing_caps_entries_and_counts_the_rest`, `listing_caps_bytes`, `listing_deadline_applies_inside_a_huge_member`, `sevenz_listing_header_is_bounded`, `real_caps_are_the_reviewed_ones`, `long_name_and_pax_data_are_read_only_up_to_the_cap`, `tar_oversized_extension_headers_are_refused`.

**H8. Beschädigte Archive ergeben eine Fehlermeldung, keinen Absturz;
verschlüsselte ZIP-Mitglieder werden mit Grund übersprungen, ein
verschlüsseltes 7z-Archiv wird als Ganzes abgelehnt.**
`tzw-archive/src/safe.rs:266-271`, `tzw-archive/src/sevenz.rs:59-61`, `:109-113` –
Test: `damaged_archives_are_errors_not_panics`; verschlüsselte Mitglieder und Archive: kein Test.

**H9. Ein vorhandenes Archiv wird nur nach Rückfrage ersetzt;** seine
Rechte bleiben.
`tzw-core/src/app/archive.rs:312-327`, `tzw-archive/src/lib.rs:1248-1250`, `:1315-1321` –
Test: `existing_archive_asks_before_replacing`, `create_refuses_existing_output_and_overwrites_on_request`, `replacing_an_archive_keeps_its_mode`.

**H10. Ein Archiv wird nie in sich selbst gepackt** (Gerät und Inode, auch
über Links).
`tzw-archive/src/lib.rs:1251-1287`, `tzw-core/src/app/archive.rs:290-306` –
Test: `create_refuses_to_write_into_a_source`, `packing_into_a_link_to_a_source_is_refused`.

**H11. Packen speichert keine Links und Spezialdateien;** jede Quelle wird
ohne Linkfolgen und ohne Blockieren geöffnet, muss noch dieselbe Datei sein
und liefert genau die erwartete Größe.
`tzw-archive/src/lib.rs:1288-1295`, `:1388-1447`, `tzw-sys/src/at.rs:120-128` –
Test: `create_skips_symlinks_and_specials_and_refuses_unsafe_names`; dass die Quelle dieselbe Datei bleiben muss und genau die erwartete Größe liefert: kein Test.

**H12. Ein neues Archiv entsteht als temporäre Datei, wird auf die Platte
geschrieben (`sync_all`) und bekommt erst dann seinen Namen;** bei Fehler
oder Abbruch gibt es kein Archiv, die Markierungen bleiben.
`tzw-archive/src/lib.rs:1314-1366`, `tzw-archive/src/zip.rs:181`, `tzw-archive/src/tar.rs:510`, `tzw-archive/src/sevenz.rs:214` –
Test: `cancelled_pack_leaves_no_archive_and_keeps_tags`.

**H13. Entpacken aus dem Archivbaum nimmt genau die gewählten Mitglieder,
und bei doppelten Namen gilt das letzte.** Eine Datei ist genau dieses
Mitglied, ein Verzeichnis sein Zweig (kein Treffer über den Anfang eines
Namens). Kommt ein Pfad mehrfach vor, zählt nur das letzte Mitglied samt
seiner Art (folgt auf eine Datei ein Link gleichen Namens, entsteht keine
Datei); hat ein Verzeichnis den Pfad, gewinnt es, und die Datei wird mit
Grund übersprungen. Der Baum zeigt dasselbe.
Verhindert: dass ein überdecktes früheres Mitglied doch auf die Platte
kommt, und dass ein Name mehr trifft, als der Baum zeigt.
`tzw-archive/src/lib.rs:1161-1194`, `:1073-1154`, `tzw-core/src/archive_tree.rs:243-334` –
Test: `a_file_selects_only_itself_and_a_directory_its_branch`, `the_last_member_of_a_path_wins_in_tar_and_zip`, `the_last_members_kind_wins_too`, `a_directory_beats_a_file_of_its_path_in_either_order`, `duplicates_show_the_last_member`, `file_and_directory_of_one_name_keep_the_directory`.

**H14. Unzulässige Namen werden beim Entpacken aus dem Archivbaum
übersprungen und gezählt, nie geschrieben.** Sie werden wie in H1 geprüft,
aber ein einziger schlechter Name macht das Archiv nicht unbrauchbar; alle
Namen sind vor dem ersten geschriebenen Byte geprüft (bei TAR durch ein
vollständiges Lesen). Der Baum zeigt solche Mitglieder nicht, die Meldung
zählt sie. Ohne diese Betriebsart (Voreinstellung der Bibliothek) wird das
Archiv wie in H1 abgelehnt.
Verhindert: Schreiben außerhalb des Zielordners („Zip Slip“) auch dann,
wenn ein Archiv gemischt ist.
`tzw-archive/src/lib.rs:1112-1125`, `tzw-core/src/app/extract.rs:700-705`, `tzw-core/src/archive_tree.rs:243-249` –
Test: `unsafe_names_refuse_by_default_and_are_counted_when_skipped`, `a_hostile_archive_writes_nothing_outside_the_destination`, `a_hostile_tar_shows_only_safe_names`, `unsafe_names_are_left_out_and_counted`.

**H15. Ein geöffnetes Archiv rührt die Platte nicht an und lässt nur
erlaubte Befehle zu.** Der Baum entsteht allein aus dem Archiv (keine
Verzeichnisse der Platte, eine leere Liste von Einhängepunkten, das
Nachlesen eines Verzeichnisses kehrt sofort zurück). Jeder Befehl, der
liest, schreibt, löscht, Programme startet oder einen anderen Baum meint,
antwortet „Not available inside an archive“. Die Liste der erlaubten
Befehle ist ein erschöpfendes `match` ohne Auffangzweig: ein neuer Befehl
kompiliert erst, wenn über ihn entschieden ist.
Verhindert: dass ein Befehl für die Platte (Löschen, Verschieben, Prune ...)
auf die erfundenen Pfade des Archivs oder auf den Baum dahinter wirkt.
`tzw-core/src/app/archive_session.rs:131-183`, `:569-590`, `tzw-core/src/archive_tree.rs:162-214`, `tzw-core/src/tree.rs:308-345`, `tzw-core/src/app/mod.rs:1121-1124` –
Test: `every_refused_key_is_refused_in_every_window`, `allowed_keys_do_not_touch_the_disk`, `esc_in_the_directory_window_restores_the_real_tree`.

**H16. Das Lesen eines Archivs als Baum ist begrenzt:** höchstens 100 000
Einträge (die Verzeichnisse zählen mit, ein Name mit 128 Ebenen kann nicht
Millionen davon machen), 16 MiB an Namen und 2 Sekunden. Was darüber
hinausgeht, fehlt, und die Meldung beim Öffnen sagt es.
Verhindert: Speicher- und Zeitverbrauch durch ein kleines, bösartiges
Archiv.
`tzw-core/src/archive_tree.rs:67-93`, `:162-214` –
Test: `listing_limits_make_the_tree_incomplete`, `deep_names_are_bounded_by_the_entry_limit`.

**H17. Ein Archiv, das sich seit dem Öffnen oder während des Entpackens
ändert, wird abgelehnt.** Beim Öffnen und nach jedem F3 merkt sich das
Programm Gerät, Inode, Art, Größe und Änderungszeit der Archivdatei (vor dem
Lesen aufgenommen). Vor C, Strg-C, Alt-C (beim Start und noch einmal vor dem
Auftrag) und vor V und O wird sie verglichen; weicht etwas ab oder fehlt die
Datei, wird nichts entpackt: „The archive changed since it was opened; press
F3 to read it again“. Innerhalb eines Auftrags merkt sich die erste Runde je
Mitglied Name und Art; weicht die zweite ab, endet er mit „the archive
changed during the extraction“, bevor ein weiteres Mitglied geschrieben
wird.
Verhindert: dass ein Archiv, das nach dem Öffnen oder nach der Prüfung der
Namen ausgetauscht wird, ungeprüfte oder andere Mitglieder entpackt, als der
Baum zeigt.
`tzw-archive/src/lib.rs:983-989`, `:1032-1043`, `tzw-core/src/app/archive_session.rs:72-82`, `:250-271`, `:356`, `:598`, `tzw-core/src/app/extract.rs:159`, `:204`, `:389-393`, `:533-535` –
Test: `an_archive_changed_between_the_passes_is_refused`, `every_extraction_refuses_a_changed_archive`, `a_change_while_the_prompt_is_open_is_refused_at_the_end`, `f3_takes_the_changed_archive_as_the_new_one`.

**H18. Entpacken aus einem geöffneten Archiv überschreibt nie das Archiv
selbst.** Vor dem Auftrag wird geprüft, ob ein Ziel dieselbe Datei wie das
Archiv ist (Gerät und Inode, auch über Links); dann endet der Befehl mit
„Cannot extract ... over the archive itself“. Besteht der Name der ersten
Ebene im Ziel als Datei, endet er ebenfalls vor dem Auftrag.
Verhindert: ein ersetztes Archiv, aus dem weitergelesen wird.
`tzw-core/src/app/extract.rs:486-518`, `:456-470` –
Test: `a_member_never_replaces_the_open_archive`, `current_into_a_file_of_the_first_levels_name_is_refused_before_the_job`.

**H19. Ein TAR-Archiv wird nach seinen Köpfen gelesen; im Rahmen der unter
„Grenzen“ genannten Einschränkungen wird, was sich nicht verlässlich lesen
lässt, abgelehnt oder aufgelistet und übersprungen, und Sparse-Daten werden
nicht als Dateiinhalt entpackt.** Das
Programm schreitet selbst von Kopf zu Kopf, nicht die Bibliothek. Ein
pax-Eintrag `size` gilt für das nächste Mitglied (auch für Links und
Verzeichnisse): Mitglieder über 8 GiB, mit `tar --format=posix` gepackt,
werden vollständig aufgelistet und entpackt. Eine ungültige pax-Größe, eine
Größe in einem globalen pax-Kopf, ein zweiter pax-Kopf nach einem, der ein
`size`- oder `GNU.sparse.*`-Feld trägt (sonst ersetzt der zweite den ersten,
wie bei GNU tar), ein Größenfeld über `i64::MAX` und ein unlesbares Größenfeld (auch bei vorhandener
pax-Größe) sind Fehler („damaged“); reichen die Daten nicht für die Größe,
endet es mit „member data cut off“, ohne dass etwas geschrieben wird.
Links, Geräte, Verzeichnisse und FIFOs (Typ 1 bis 6) mit einer Größe im Kopf
ohne Daten zählen wie bei GNU tar als Größe 0. Alte GNU-Sparse-Mitglieder
(`S`) und pax-Sparse-Dateien (`GNU.sparse.*`) werden aufgelistet (die
Erweiterungsblöcke der Karte werden überlesen, höchstens 64 MiB), die
folgenden Mitglieder bleiben sichtbar, und sie werden nie entpackt: Überspringen
mit „special file not extracted“. NUL-Auffüllung beendet die pax-Einträge.
Verhindert: dass Mitglieder hinter einem falsch gemessenen Mitglied ohne
Meldung verschwinden (in den abgedeckten Fällen), und dass die Daten einer
Sparse-Datei als Dateiinhalt entpackt werden.
`tzw-archive/src/tar.rs:31`, `:37`, `:106-113`, `:124-134`, `:139-146`, `:151-154`, `:160-173`, `:179-217`, `:230-248`, `:254-357`, `:366-372`, `:381`, `:391-413`, `:417-421`, `:435-438`, `:475-476` –
Test: `tar_pax_size_overrides_the_header_size`, `tar_pax_size_counts_against_the_size_cap`, `tar_pax_size_over_8_gib_without_the_data_is_an_error`, `tar_bad_pax_size_is_an_error`, `tar_pax_size_applies_to_the_next_member_only`, `tar_pax_size_in_a_global_header_is_refused`, `tar_pax_size_followed_by_another_pax_header_is_refused`, `tar_gnu_binary_size_field_is_read`, `tar_damaged_header_block_is_an_error`, `tar_oversized_binary_size_field_is_an_error`, `tar_pax_size_does_not_excuse_a_bad_size_field`, `tar_pax_size_counts_for_members_of_every_type`, `tar_global_header_padding_is_accepted_and_damage_refused`, `tar_oversized_extension_headers_are_refused`, `tar_members_after_a_gnu_sparse_member_are_listed`, `tar_sparse_flag_counts_only_in_a_gnu_sparse_header`, `tar_cut_off_sparse_map_is_an_error_after_the_member`, `tar_pax_sparse_members_are_skipped_with_a_reason`, `tar_size_field_of_members_without_data_is_not_skipped`, `tar_gz_read_is_cancelled_on_both_sides_of_the_decoder`, `long_name_and_pax_data_are_read_only_up_to_the_cap`, `sparse_map_is_read_only_up_to_the_cap`, `pax_size_values`, `pax_last_record_of_a_key_counts`, `tar_pax_member_over_8_gib_is_read_completely` (ignoriert); er braucht eine 8,6-GB-Sparse-Datei und wurde nicht ausgeführt.

## I. Programme starten (Öffnen, Bearbeiten, Vergleichen, Ausführen, F1)

**I1. Beim Öffnen, Bearbeiten und Vergleichen liest keine Shell die
Dateinamen:** Sie werden als einzelne, absolute Argumente übergeben, gleich
welche Zeichen sie enthalten (`diff` im Terminal läuft über `/bin/sh`,
bekommt die Namen aber als Parameter `"$@"`).
Verhindert: dass ein Dateiname wie `;rm -rf ~` oder `-x` als Befehl oder
Option gelesen wird.
`tzw-ui/src/launch.rs:157-184`, `:357-378`, `:592-602`, `:632-634`, `:704-718`, `tzw-core/src/app/launch.rs:73-78`, `:98` –
Test: `names_with_spaces_and_dashes_stay_single_arguments`, `command_lines_are_split_without_a_shell`.

**I2. `diff` bekommt die Dateien nach `--`.**
`tzw-ui/src/launch.rs:763-767` – Test: `diff_in_terminal_is_the_last_resort`.

**I3. Jedes Programm wird mit seinem absoluten Pfad gestartet, gesucht nur
in den absoluten `PATH`-Einträgen.** Das gilt für alles, was TZreeWin
selbst startet: `/bin/sh` für X und Alt-X, Terminal, Editor,
Vergleichsprogramm (auch `diff` im Terminal), „Open with“, PDF-Betrachter
und mit O gestartete Programme. Leere, `.`- und relative Einträge in `PATH`
werden übergangen (ein Eintrag `~/…` gilt im Home-Ordner); ein Programm,
das nur dort läge, gilt als nicht
gefunden („No such file or directory“). Ein relativer Pfad mit `/` (`./x`,
`bin/x`, `~/x`) in der Konfiguration oder bei „Open with“ wird abgelehnt:
„a relative path is not started; give the full path“. Jedes gestartete
Programm bekommt ein bereinigtes `PATH` aus den absoluten Einträgen (ohne
solche: `/usr/local/bin:/usr/bin:/bin`), auch Anwendungen, die über den
Desktop (GIO) gestartet werden.
Verhindert: dass ein Programm, das TZreeWin selbst startet, unter gleichem
Namen aus dem gerade angezeigten Ordner kommt, auch nicht aus einer
Befehlszeile von X heraus. (Anwendungen des Desktops sucht GLib, siehe
„Grenzen“.)
`tzw-ui/src/launch.rs:113-208`, `:457-477`, `:763-767`, `tzw-ui/src/gtk/launcher.rs:84-93` –
Test: `programs_are_found_only_in_absolute_path_entries`, `programs_are_started_by_their_absolute_path`, `a_program_in_the_browsed_folder_is_not_started_through_a_relative_path_entry`, `started_programs_get_only_absolute_path_entries`, `diff_in_the_terminal_is_started_by_its_absolute_path`.

**I4. Mehr als fünf markierte Dateien öffnen oder bearbeiten erst nach
Rückfrage.**
`tzw-core/src/app/launch.rs:19-20`, `:94-122` – Test: `ctrl_takes_the_tagged_files_and_asks_above_five`.

**I5. X / Alt-X führen nur eine ausdrücklich eingegebene und mit Enter
bestätigte Befehlszeile aus;** eine leere Zeile startet bei X nichts (bei
Alt-X öffnet sie nur ein Terminal), eine angebotene ausführbare Datei steht
in Anführungszeichen.
`tzw-core/src/app/launch.rs:124-168` –
Test: `x_without_a_command_beeps_and_starts_nothing`, `x_in_a_file_window_offers_an_executable_file`.

**I6. F1 startet den PDF-Betrachter ohne Shell;** nur bekannte Betrachter
bekommen ein Sprungziel.
`tzw-ui/src/session.rs:509-547`, `tzw-ui/src/launch.rs:84-97` – Test: `f1_spawns_the_viewer_with_the_destination`, `unknown_viewer_has_no_jump`.

**I7. Öffnen (O, Ctrl-O) fragt, bevor es ein Programm startet:** „Run
<Name>?  Yes  No“, bei mehreren markierten „Run <n> programs?  Yes  No“.
Nur Y startet, N und Esc starten nichts, jede andere Taste piept und lässt
die Frage stehen. Als Programm gilt eine ausführbare Datei, die mit `#!`
oder als ELF-Binary (Linux) bzw. Mach-O-Binary (macOS) beginnt, und eine Datei, die der Desktop ausführen
statt anzeigen würde: Programmtypen (Desktop-Einträge, Skripte,
Windows-Programme, Java-Archive, AppImages) mit einer anderen Anwendung
als dem Texteditor, und jede Datei, deren Anwendung ein Interpreter oder
Starter ist (Wine, Java, Mono, .NET, Python, Perl, Shells, `gio`,
`xdg-open` u. a., auch über `env` oder `flatpak run`). Nach Y wird die
Datei noch einmal angesehen: Ein Programm startet selbst, im Verzeichnis
der Datei; jede andere Datei startet die Anwendung, die der Desktop dann
für sie eingetragen hat. Andere Dateien
desselben Befehls öffnen sofort; die Frage passt auch bei langen Namen in
80 Spalten.
Verhindert: dass ein Programm oder Skript durch bloßes Öffnen anläuft.
`tzw-core/src/app/launch.rs:277-319`, `tzw-core/src/app/prompt.rs:157-158`, `tzw-ui/src/launch.rs:380-391`, `:393-455`, `:636-658`, `:784-807`, `tzw-ui/src/platform/programs.rs:6-26`, `:28-85`, `:95-121`, `tzw-ui/src/gtk/launcher.rs:36-65`, `:102-111`, `:84-93`, `tzw-ui/src/render/menu.rs:758-769` –
Test: `a_program_runs_only_after_y`, `several_programs_are_one_question_with_their_count`, `files_without_an_application_are_asked_for_after_the_run_question`, `programs_are_run_in_their_directory_after_y`, `n_or_esc_runs_nothing`, `tagged_files_open_and_the_programs_wait_for_one_question`, `a_file_the_desktop_would_run_is_asked_for_too`, `the_run_question_keeps_its_answers_visible_in_80_columns`, `applications_that_run_the_file_are_told_from_viewers`, `program_types_include_scripts_and_desktop_entries`.

**I8. Ein Mitglied eines Archivs wird nur als schreibgeschützte Kopie
geöffnet, und ein Programm fragt zuerst.** O und Alt-O geben der Anwendung
die Kopie aus einem eigenen privaten Ordner (K4), nie das Archiv. Der
Dateiname der Kopie ist der einzelne Name des Mitglieds (nie ein Pfad) und
geht wie jede Datei als ein absolutes Argument ohne Shell an die Anwendung
(I1). Die Kopie behält die Ausführungsrechte, damit die Frage „Run
<Name>?  Yes  No“ (I7) gestellt wird; Ctrl-O ist im Archiv nicht
erlaubt.
Verhindert: dass ein Mitgliedsname zur Befehlszeile wird und dass ein
Programm aus einem Archiv ohne Rückfrage startet.
`tzw-core/src/app/extract.rs:594-640`, `tzw-ui/src/session.rs:937-944`, `tzw-core/src/app/archive_session.rs:174` –
Test: `o_in_an_archive_opens_a_private_copy`, `a_program_in_an_archive_is_asked_for_first`, `o_opens_a_copy_kept_until_the_archive_is_left`, `names_with_newlines_backslashes_and_bytes`.

## J. Lesen und Anzeigen

**J1. Der Betrachter ändert nichts, außer im Hex-Editor (J6);** FIFOs blockieren ihn nicht, und eine
Datei, die ein anderes Programm während des Ansehens kürzt, führt zu einer
Meldung statt zum Absturz.
`tzw-core/src/viewer/source.rs:1-41` (Modulbeschreibung), `:72-83`, `:108-120`, `:300-309`, `tzw-sys/src/sigbus.rs:34-144` –
Test: `fifo_is_refused_without_blocking`, `file_truncated_underneath_does_not_crash`, `opening_more_maps_than_protected_slots_is_refused`.

**J2. Einlesen folgt keinen Links auf Ordner** (sie erscheinen als
Einträge); F3 liest nicht durch einen Ordner, der inzwischen ein Link ist.
`tzw-core/src/tree.rs:1580-1599`, `:951-961` –
Test: `d_symlink_loop_terminates`, `f3_never_reads_through_a_directory_that_became_a_link`.

**J3. Ein nicht lesbarer Ordner verliert nichts:** Dateien, Markierungen
und Unterordner, die bekannt waren, bleiben, der Fehler wird gemeldet.
`tzw-core/src/tree.rs:147-162` (Dateien), `:963-987` (Unterordner), `:1259-1289` (ein Einlesen, das einen Ordner nicht auflisten konnte), `:1559-1569` –
Test: `f3_keeps_what_it_knows_of_a_directory_that_cannot_be_listed`, `a_log_result_does_not_empty_a_directory_that_cannot_be_listed`.

**J4. Suchen in markierten Dateien und Inhaltsvergleich öffnen nur ohne
Blockieren;** FIFOs und Geräte werden ausgelassen.
`tzw-core/src/viewer/source.rs:300-309`, `tzw-core/src/compare.rs:269-281` –
Test: `fifo_and_missing_files_are_unreadable_not_blocking`, `content_with_zero_byte_files_leaves_out_fifos`.

**J5. Vergleichen (C, Alt-C) setzt nur Markierungen, nimmt keine weg;** ein
abgebrochener Vergleich markiert nichts.
`tzw-core/src/compare.rs:397-471` – Test: `existing_tags_stay`, `esc_aborts_without_touching_tags`, `esc_after_the_first_file_leaves_the_tags_as_before`, `esc_while_the_second_branch_is_read_leaves_the_tags_as_before`.

**J6. Der Hex-Editor schreibt nur die geänderten Bytes und nur in die Datei,
die gelesen wurde.** `E` im Modus Hex überschreibt Bytes an Ort und Stelle;
die Größe ändert sich nie. Vor dem Schreiben muss der Pfad noch dieselbe Datei
nennen, die gelesen wurde (Gerät, Inode, Art, Größe und Änderungszeit des
offenen Lesezugriffs). Der Schreibzugriff wird über einen `O_PATH`-Zugriff
geöffnet (so wird keine FIFO und kein Gerät geöffnet), sein Zustand wird mit
dem des Lesezugriffs verglichen, und die zu ersetzenden Bytes werden
zurückgelesen und verglichen. Geschrieben wird nur jede Folge geänderter
Bytes (nichts wird angelegt oder gekürzt), danach `fsync`. Eine Archivliste,
eine leere, ersetzte oder geänderte Datei und alles, was keine gewöhnliche
Datei ist, werden abgelehnt; die Änderungen bleiben im Editor
(„Not saved: …“).
Verhindert: Schreiben in eine andere, ersetzte oder inzwischen geänderte Datei,
ein Wachsen oder Kürzen der Datei.
`tzw-core/src/viewer/hexedit.rs:336-365`, `:613-725`, `tzw-core/src/viewer/source.rs:157-206`, `tzw-sys/src/write_open.rs:16-98` –
Test: `a_file_replaced_by_rename_is_refused_and_the_changes_kept`, `a_file_swapped_in_after_the_check_is_refused`, `a_fifo_swapped_in_after_the_check_is_not_opened`, `the_checked_handle_opens_no_fifo`, `a_rewrite_at_the_edited_offset_with_the_time_restored_is_refused`, `only_the_runs_of_changed_bytes_are_written`, `a_failed_flush_is_not_reported_as_success`, `an_archive_listing_is_not_editable`.

**J7. Der Hex-Editor ist für ein Mitglied eines Archivs nicht zugelassen,**
auch dann nicht, wenn das Mitglied selbst ein Archiv ist und in einer
anderen Ansicht (A, D, H, J, W) erscheint. Meldung „Edit: not available for a
member of an archive“.
Verhindert: Schreiben in die private Kopie und der falsche Eindruck, das
Archiv zu ändern.
`tzw-core/src/viewer/hexedit.rs:342-344`, `tzw-core/src/app/archive.rs:387-396`, `tzw-core/src/viewer/mod.rs:328-338` –
Test: `v_refuses_to_edit_the_copy`, `a_nested_archive_stays_a_read_only_member_in_every_mode`.

## K. Eigene Dateien des Programms

**K1. Verlauf, Einstellungen und Farben sind privat (0600) und werden in
einem Schritt ersetzt;** Namen, die kein UTF-8 sind, werden nicht
gespeichert.
`tzw-core/src/input.rs:28-46`, `tzw-ui/src/settings.rs:50-77`, `tzw-ui/src/colors.rs:253-285`, `tzw-ui/src/history.rs:63-76` (Namen, die kein UTF-8 sind) –
Test: `files_are_private_and_lossy_texts_are_not_stored`, `an_unwritable_store_is_reported_not_fatal`; beide Tests prüfen nur die History: 0600 und das Ersetzen in einem Schritt bei Einstellungen und Farben: kein Test.

**K2. Das Absturzprotokoll folgt keinem Link und wird privat (0600)
angelegt** (die Rechte gelten beim Anlegen; eine schon vorhandene Datei
behält ihre).
`tzw-ui/src/crash.rs:23-46` – Test: `the_crash_log_is_appended_with_mode_0600`; dass ein Link abgelehnt wird: kein Test.

**K3. Archivlisten für den Betrachter liegen in einem privaten temporären
Ordner (0700, Datei 0600) und werden beim Schließen entfernt.**
`tzw-core/src/app/archive.rs:412-500` – Test: `closing_the_listing_removes_the_temporary_file`, `view_on_an_archive_shows_its_listing_and_mode_keys_show_the_file` (0700 des Ordners); 0600 der Datei: kein Test.

**K4. Kopien von Archivmitgliedern (V, O) liegen in einem privaten Ordner
(0700), sind schreibgeschützt, begrenzt und werden entfernt.** Kopiert
werden nur reguläre, nicht verschlüsselte Dateien bis 256 MiB und nur, wenn
dort die Platzreserve von H6 bleibt. Der Ordner entsteht exklusiv (ein
vorhandener Name, auch ein Link, wird nie benutzt) unter
`$XDG_RUNTIME_DIR`, sonst im temporären Ordner. Entfernt wird die Kopie
beim Schließen des Betrachters (V), beim Verlassen des Archivs oder
Beenden des Programms (O) und sofort bei Fehler oder Abbruch.
Verhindert: lesbare oder schreibbare Reste für andere Benutzer, volle
Platten und Kopien, die liegen bleiben.
`tzw-core/src/app/extract.rs:523-590`, `:594-640`, `:119-123`, `tzw-core/src/app/archive.rs:425-474`, `tzw-core/src/app/archive_session.rs:428-469`, `tzw-ui/src/session.rs:693`, `tzw-core/src/app/viewer.rs:94-96` (die Kopie geht mit dem Betrachter) –
Test: `v_views_a_read_only_copy_that_goes_with_the_viewer`, `a_failed_view_removes_its_copy`, `o_opens_a_copy_kept_until_the_archive_is_left`, `the_end_of_the_program_removes_every_copy`, `members_over_the_size_cap_are_not_copied`, `private_directories_are_0700_and_fall_back_to_the_temp_dir`.

Zusammen: 107 Schutzmaßnahmen in 11 Gruppen.

## Grenzen

Was TZreeWin nicht schützt oder nicht erhält:

- **Kein Papierkorb.** Löschen, Prune und Überschreiben sind endgültig.
- **Kopien erhalten nicht alles:** Eigentümer und Gruppe (die Kopie gehört
  dem Benutzer), erweiterte Attribute und ACLs, setuid-/setgid-Bits,
  harte Links (werden getrennte Dateien), Zeiten symbolischer Links. Ob
  Lücken in Dateien (sparse files) erhalten bleiben, hängt vom
  Dateisystem ab. Kopien werden nur an der Größe geprüft, nicht am Inhalt.
  Ein Graft auf ein anderes Dateisystem hat dieselben Grenzen. Verschieben
  und Umbenennen innerhalb eines Dateisystems erhalten alles, solange das
  Dateisystem umbenennen kann. Muss es kopieren (über einen Bind-Mount
  hinweg oder ohne „umbenennen ohne Ersetzen“ und ohne harte Links, etwa
  bei manchen FUSE- und Netzwerk-Dateisystemen), gelten dieselben Grenzen
  wie beim Kopieren.
- **Kopieren und Mirror zwingen die Daten nicht auf die Platte.** Verschieben
  durch Kopieren (B5), Umbenennen durch Kopieren (D6), Graft (`syncfs`) und
  Packen (`sync_all`) tun es; Kopieren von Dateien, Mirror und Entpacken
  nicht, dort bleibt ja die Quelle. Nach dem Kopieren auf einen USB-Stick
  muss der Stick ordentlich ausgehängt werden, bevor er abgezogen wird.
  Das Schreiben auf die Platte am Ende eines Verschiebens („Writing to
  disk“) lässt sich nicht abbrechen; die Fortschrittsanzeige zeigt es auch beim
  einzelnen Schreiben (FUSE, gleiches Dateisystem).
- **Vor Linux 5.8 meldet `syncfs` keine Schreibfehler.** Die Daten werden
  geschrieben, aber ein Ein-/Ausgabefehler beim Zurückschreiben kann
  unbemerkt bleiben; die Quelle wird dann trotzdem entfernt. `syncfs`
  schreibt außerdem die Daten anderer Programme auf demselben Dateisystem
  mit; scheitert es an deren Daten, bleiben alle wartenden Quellen
  (auf der sicheren Seite).
- **Zwischen der letzten Prüfung und dem Entfernen bleibt ein kurzer
  Moment.** Löschen, Verschieben und Umbenennen prüfen die Datei im
  geöffneten Ordner (B16, B17) und entfernen bzw. benennen sie unmittelbar
  danach um. Ersetzt ein anderes Programm sie genau in diesem Augenblick,
  trifft der Befehl die neue Datei. Der Weg dorthin ist geschützt.
- **Die Prüfung „seit dem Einlesen geändert“ sieht nur Gerät, Inode, Art,
  Größe und Änderungszeit.** Eine Änderung nur der Rechte oder des
  Eigentümers gilt nicht als Änderung;
  eine neue Datei mit gleicher Größe und gleicher Änderungszeit am selben
  Inode auch nicht. Auf vfat, exFAT, CIFS/SMB und FUSE (also auch ntfs-3g,
  sshfs, exfat-fuse) erfindet das Dateisystem die Inode-Nummern; dort gilt
  eine andere Inode-Nummer auf demselben Gerät als dieselbe Datei, wenn Art,
  Größe und Änderungszeit stimmen. Änderungszeiten werden auf ganze
  Sekunden verglichen, wenn eine Seite keine Sekundenbruchteile hat.
  Kopieren prüft den Stand nicht, es nimmt die Datei, wie sie jetzt ist.
- **`/proc` muss eingehängt sein.** Ohne `/proc/self/mountinfo` lässt sich
  die Mount-Liste nicht lesen, und alle schreibenden Befehle außer dem
  Speichern im Hex-Editor lehnen ab (F2);
  Attribute und Datum erreichen die Datei zudem über `/proc/self/fd`.
  Auf macOS wird stattdessen `getfsstat` genutzt, das kein `/proc` braucht (scheitert es, gilt die Liste als unlesbar, F2).
- **Packen liest seine Quellen über den Pfad.** Ein Ordner auf dem Weg, der
  inzwischen ein Link ist, wird dabei gefolgt; es wird nur gelesen, nichts
  geändert.
- **Ob Öffnen ein Programm startet, wird teils geschätzt.** Ausführbare
  Dateien (`#!`, ELF; unter macOS `#!`, Mach-O) werden sicher erkannt. Bei anderen Dateien entscheidet
  der Programmtyp oder eine Liste bekannter Interpreter und Starter (I7). Ein
  unbekannter Interpreter, den der Desktop als Anwendung für einen Typ
  eingetragen hat, der nicht als Programmtyp gilt, wird nicht erkannt; die
  Datei öffnet dann ohne Frage. Umgekehrt fragt O bei einem Programmtyp
  auch dann, wenn die Anwendung ihn nur anzeigt, aber nicht der Texteditor
  ist. Nach Y wird die Datei noch einmal angesehen; was die gestartete
  Anwendung danach liest, prüft TZreeWin nicht mehr.
- **X / Alt-X übergeben die Zeile unverändert an `sh -c`.** Was dort steht,
  wird ausgeführt. Die Shell bekommt das bereinigte `PATH` (I3); eine
  Shell im Terminal, die ihre Startdateien liest, kann `PATH` aber wieder
  anders setzen.
- **Als root gibt es keine zusätzlichen Sperren.** Außer der Spitze des
  Baums, `/`, dem Home-Verzeichnis mit allem darüber, den Einhängepunkten
  und Zweigen, die einen enthalten, ist kein Verzeichnis besonders
  geschützt. `/`, das
  Home-Verzeichnis und die Verzeichnisse darüber sind nur vor Prune und
  Graft geschützt; umbenannt werden können sie (außer als Baumwurzel oder
  Einhängepunkt). Alles andere regeln die Dateirechte.
- **Prune löscht alles, was beim Ausführen im Zweig auf der Platte liegt** –
  auch durch Filter oder Ctrl-H ausgeblendete Dateien und Dateien, die
  nach dem Einlesen entstanden sind. Die Warnung der Frage nennt nur nicht
  eingelesene Teile.
- **Ein abgebrochener oder unvollständiger Graft auf ein anderes
  Dateisystem** lässt die bis dahin kopierten Teile am Ziel liegen; die
  Quelle bleibt vollständig.
- **Anwendungen des Desktops startet GLib.** Bei Öffnen, Bearbeiten ohne
  eingestellten Editor und bei F1 mit einem anderen PDF-Betrachter als
  Xreader oder Evince sucht
  GLib das Programm des Desktop-Eintrags. Ab GLib 2.76 sucht es mit dem
  bereinigten `PATH`; ältere Versionen nehmen das `PATH` von TZreeWin
  selbst. Ein relativer Eintrag gilt dann im Arbeitsordner (Startverzeichnis)
  von TZreeWin; ist das zufällig der angezeigte Ordner, kann ein Programm
  gleichen Namens von dort starten.
- **Nach einem harten Abbruch** (Absturz des Systems, `kill -9`,
  Stromausfall) können temporäre Dateien `.tzw-copy-<pid>-<n>`,
  `.tzw-<pid>-<n>.part` (auch neben einem neuen Archiv) und
  `<Einstellungsdatei>.tmp<pid>` sowie die privaten Ordner
  `tzreewin-<pid>-<n>` (Archivlisten, Kopien von Mitgliedern) liegen bleiben.
  Sie werden nicht automatisch aufgeräumt.
- **Kopieren prüft den freien Platz nicht vorher.** Ein volles Ziel führt
  zu einem Fehler für die Datei, ihre Teilkopie wird entfernt. Die
  Platzreserve gilt nur beim Entpacken.
- **Archive:** RAR wird nicht unterstützt; verschlüsselte ZIP-Mitglieder,
  Links und Spezialdateien werden übersprungen, ein verschlüsseltes
  7z-Archiv wird als Ganzes abgelehnt; ZIP-Namen mit `\` bleiben
  ein Dateiname; Sparse-Dateien in einem TAR (altes GNU `S`, pax
  `GNU.sparse.*`) werden aufgelistet und übersprungen, nie entpackt; nicht
  behandelt und ohne Test: das Sparse-Format von star (eine Erwartung nach
  der Formatbeschreibung, keine Codestelle); eine pax-Sparse-Datei, deren
  Karte im pax-Kopf über 1 MiB groß ist („pax header too long“, die Liste
  bricht ab; `tzw-archive/src/tar.rs:31`); ein pax-Eintrag `linkpath`
  (ignoriert: das Ziel eines Hardlinks stammt aus dem Kopf oder dem langen
  GNU-Linknamen, ein Link mit dem Kopfziel a und `linkpath` b wird also mit
  dem Inhalt von a entpackt; `tzw-archive/src/tar.rs:200-212`, `:445-447`);
  `path` und `mtime` in einem globalen pax-Kopf (ignoriert, GNU tar wendet den
  Pfad an; `tzw-archive/src/tar.rs:402-413`); und ein Mitglied der Typen 1
  bis 6 (Links, Geräte, Verzeichnisse, FIFOs), das wirklich Daten ohne
  pax-`size` mitführt (`tzw-archive/src/tar.rs:151-154`): die Daten werden für
  den nächsten Kopf gehalten, meist ein Fehler, beginnen sie aber mit einem
  Nullblock, fehlen die folgenden Mitglieder ohne Meldung (GNU tar verliert
  sie ebenfalls); beim Schreiben eines TAR
  werden Zeiten vor 1970 zu 1970-01-01
  (`tzw-archive/src/tar.rs:518-522`); in einem neu geschriebenen ZIP wird nur
  das Jahr der DOS-Zeit auf 1980 oder 2107 gesetzt (`tzw-archive/src/zip.rs:58-77`),
  und die erweiterte Zeitangabe reicht nur von 1970 bis 2106; eine bei einer Mitgliedsgrenze abgeschnittene, unkomprimierte
  TAR-Datei wird nicht erkannt; entpackte Dateien werden nicht mit
  `fsync` geschrieben.
- **Archivansicht:** Ein Archiv kann nicht auf einer Seite des geteilten
  Bildschirms stehen; der geteilte Bildschirm ruht, solange das
  Archiv offen ist. Ändert ein anderes Programm das Archiv, während es offen
  ist, zeigt der Baum den alten Stand bis F3; eine Änderung seit dem Öffnen oder
  F3 (Gerät, Inode, Art, Größe, Änderungszeit der Datei) lehnt das Entpacken ab
  (H17); eine Änderung, die das nicht verändert (gleiche Größe und Zeit am
  selben Inode), bleibt unbemerkt, und innerhalb eines Auftrags prüft die
  zweite Runde nur Name und Art, nicht den Inhalt.
  Archive in Archiven lassen sich nicht als Baum öffnen (nur als Mitglied
  ansehen). Bei 7z ordnet TZreeWin ein Mitglied über die Adresse des Eintrags
  in der Liste der Bibliothek zu; gibt eine künftige Version ihre Einträge
  anders heraus, scheitert das Entpacken mit einer Meldung, schreibt aber
  nichts Falsches. Die Kopien von O stehen in der Liste `watched` der
  Anwendung; liegt ihr privater Ordner in einem eingelesenen Baum, kann die
  Datei dort kurz erscheinen. Beendet man das Programm, während V eine Kopie
  macht, bleibt sie bis zum Ende des abgebrochenen Auftrags liegen.
- **Netzwerk:** Einige Lesezugriffe auf Freigaben laufen noch im
  Bedienfaden und können bei einem Server, der nicht mehr antwortet,
  hängen (siehe `docs/behaviour-notes.md`, Abschnitt 2). Ob eine Freigabe
  belegt ist, erkennt das System nur bei offenen Dateien, nicht bei einem
  Programm, dessen aktueller Ordner dort liegt.
- **Datum:** Sekundenbruchteile gehen beim Setzen über die Zeile verloren;
  in der doppelten Stunde am Ende der Sommerzeit kann der andere Zeitpunkt
  gewählt werden; eine Zeit, die das Dateisystem nicht speichern kann,
  kürzt der Kern ohne Fehlermeldung.
- **Umbenennen nur der Groß-/Kleinschreibung** auf einem Dateisystem ohne
  Unterscheidung (vfat) wird als Konflikt gemeldet und nicht ausgeführt.
- **Hex-Editor:** Das Speichern ändert eine Datei unter allen ihren Namen
  (harte Verknüpfungen); die anderen Namen zeigen im Verzeichnisbaum bis zum
  Neulesen die alte Zeit. Nicht gespeicherte Änderungen gehen beim Schließen
  des Fensters ohne Rückfrage verloren. Änderungen auf Zeilen, die nach
  einer Verkleinerung des Fensters nicht mehr sichtbar sind, werden trotzdem
  gespeichert. Zwischen der letzten Prüfung (dem Zurücklesen der zu
  ersetzenden Bytes) und dem Schreiben bleibt ein kurzer Moment; was ein
  anderes Programm genau dann in die Datei schreibt, wird nicht bemerkt und
  an den geänderten Stellen überschrieben. Nach dem Speichern gibt es kein
  Rückgängigmachen.
- **Der Betrachter** fängt gekürzte Dateien mit einem Signal-Handler ab
  (unsicherer Code, `unsafe`); eine Datei, die während des Ansehens durch
  Umbenennen ersetzt wird, bemerkt er nicht.
- **macOS:** Auf macOS gelten die Schutzmaßnahmen mit den folgenden
  Unterschieden. Sie stammen aus dem Lesen des Codes (die Module mit
  `cfg(target_os = "macos")` in `tzw-sys` und `tzw-ui/src/platform` und den
  macOS-Code von GLib); das Programm lief dort beim Autor (auf einem Intel- und einem
  Apple-Silicon-Mac), die hier genannten Unterschiede wurden dort aber nicht
  getestet, und die Linux-Race-Tests werden dort nicht gebaut. **B16:** Ordner werden mit
  `O_RDONLY | O_DIRECTORY` und unterhalb der Wurzel mit `O_NOFOLLOW`
  geöffnet (es gibt kein `O_PATH`; `tzw-sys/src/fd.rs:694`, `:732-743`);
  ein Ordner, der nur betreten, aber nicht gelesen werden darf, wird
  abgelehnt. **G1, G2:** das Ziel wird als geöffneter Elternordner plus
  Eintragsname gehalten, und `fchmodat` / `utimensat` wirken auf diesen
  Namen mit `AT_SYMLINK_NOFOLLOW` (`tzw-sys/src/target.rs:119-246`); wird der
  Eintrag zwischen letzter Prüfung und Änderung umbenannt und nimmt eine
  andere Datei den Namen ein, trifft die Änderung die neue Datei. Die
  Linux-Race-Tests dazu werden auf macOS nicht gebaut
  (`tzw-sys/tests/target.rs:72`, `:102`, `:124`,
  `tzw-core/tests/target_race.rs:2`). **E9:** es gibt kein `openat2`; Prune
  erkennt ein fremdes Dateisystem nur an der Gerätenummer
  (`tzw-sys/src/fd.rs:816-832`), wie Linux vor 5.6: ein Bind-Mount desselben
  Dateisystems, der erst während der Operation erscheint, wird nicht
  erkannt. **J1:** der SIGBUS-Backstop ist für macOS mitübersetzt
  (`tzw-sys/src/sigbus.rs:20`), sein Test läuft aber nur unter Linux
  (`tzw-sys/tests/sigbus.rs:4`). Der Autor des Ports berichtet, dass das
  Kürzen einer privat eingeblendeten Datei auf macOS kein `SIGBUS` auslöst
  und der Betrachter dann Nullbytes zeigt; ein Test dazu liegt hier nicht
  vor. **J6:** der Pfad wird geprüft, dann wird die Datei über ihren Pfad
  mit `O_NONBLOCK | O_NOCTTY` geöffnet (kein `O_PATH`-Handle), erst danach
  werden Gerät und Inode mit den geprüften verglichen; eine ersetzte Datei
  wird abgelehnt (`tzw-sys/src/write_open.rs:101-171`), ein im selben
  Augenblick untergeschobenes Gerät oder eine FIFO wird aber geöffnet (nie
  beschrieben), bevor sie abgelehnt wird. **B4, B5, E13:** Umbenennen ohne
  Ersetzen nutzt `renameatx_np(RENAME_EXCL)` mit denselben Ausweichwegen wie
  unter Linux (`tzw-sys/src/noreplace.rs:88-125`,
  `tzw-sys/src/at.rs:440-504`, `tzw-sys/src/fd.rs:787-814`). **B5, E14,
  D6:** wo Linux `syncfs` nutzt (D6: wo ein Ordner `fsync` ablehnt), ruft
  macOS `fcntl(F_FULLFSYNC)` auf dem Zielordner auf
  (`tzw-sys/src/durable.rs:120-127`); dass dies alle früheren Kopien des
  Stapels sichert, ist nicht belegt, und ein Fehler lässt die Quellen
  stehen, wie unter Linux. **F2, F3:** die Mount-Liste kommt aus
  `getfsstat` (`tzw-sys/src/mounts.rs:41-95`); scheitert der Aufruf, gilt
  die Liste als unlesbar, und schreibende Befehle lehnen ab (F2). Leerzeichen
  in Einhängepunkten und Gerätenamen (ein Automounter-Eintrag wie `map
  auto_home` ist auf macOS typisch) werden als `\040` kodiert (`:78-81`,
  `:97-99`), damit der Parser die Zeile an den Leerzeichen teilen kann; der
  Test `mountinfo_macos_format_with_spaces` füttert den Parser mit einer
  von Hand geschriebenen Zeile dieser Form, `getfsstat` und die Kodierung
  selbst führt er nicht aus. Die Kennung enthält
  die Stelle in der Liste (`:84`); wird ein Volume ausgehängt, können
  andere als geändert gelten und ein Befehl ablehnen (sichere Richtung).
  Eine nie wiederverwendete Mount-Kennung gibt es nicht (`:107-110`). **I7:**
  eine ausführbare Datei wird am Mach-O- oder `#!`-Kopf erkannt
  (`tzw-ui/src/platform/programs.rs:13-26`). Der übrige Teil von I7 gilt
  dort nicht: die Programmtypen sind Linux-MIME-Namen
  (`tzw-ui/src/platform/programs.rs:95-113`), verglichen mit
  `g_content_type_is_a` (`tzw-ui/src/gtk/launcher.rs:36-42`), das auf macOS
  `UTTypeConformsTo` fragt (GLib `gio/gcontenttype-osx.m`) und einen
  MIME-Namen daher nie trifft; GLibs macOS-Anwendungsinfo hat keine
  Kommandozeile (`gio/gosxappinfo.m`, `get_commandline` liefert `NULL`),
  die Liste der Starter (`tzw-ui/src/platform/programs.rs:28-77`) enthält
  Linux-Programmnamen, und die Prüfung fällt auf den Namen der ausführbaren
  Datei des Bundles zurück (`tzw-ui/src/gtk/launcher.rs:44-49`). Auf macOS
  bleibt nur die Kopfprüfung: ein Java-Archiv oder eine `.command`-Datei
  ohne `#!` kann ohne die Frage „Run <Name>?“ geöffnet werden. **I3:**
  `launch` der macOS-Anwendungsinfo von GLib ignoriert den Startkontext
  (`gio/gosxappinfo.m`), das bereinigte `PATH`, das
  `tzw-ui/src/gtk/launcher.rs:84-93` setzt, erreicht Anwendungen des
  Desktops dort also nicht. (Die GLib-Angaben sind aus dem GLib-Quelltext,
  aktueller `main`, gelesen; die von Homebrew installierte Version kann
  abweichen.) Ein Befehl im Terminal läuft nur dann über Terminal.app, wenn
  kein Terminal eingestellt ist (`terminal` in der Konfiguration,
  `$TERMINAL`): das Programm schreibt die Datei `tzw-launch.command` in den
  temporären Ordner des Benutzers und öffnet sie, es führt sie also die für
  `.command` eingetragene Anwendung aus (`tzw-ui/src/launch.rs:549-564`,
  `:612-628`); der Name ist fest, die Datei wird vom nächsten solchen Start
  überschrieben und nicht exklusiv angelegt, und lässt sie sich nicht
  schreiben, öffnet Terminal im Ordner ohne den Befehl und ohne Meldung.
  **F1:** nur Xreader und Evince bekommen ein Sprungziel
  (`tzw-ui/src/launch.rs:84-97`), mit einem anderen Betrachter öffnet das
  Handbuch also am Anfang.
- **Tests mit echten Einhängepunkten** (`dirops_mount`, 13 Tests) laufen
  nicht automatisch; sie brauchen einen Benutzer-Namensraum:
  `unshare -rm cargo test -p tzw-core --test dirops_mount -- --ignored`.
  Die übrigen Mount-Fälle sind mit nachgebildeten Mount-Listen getestet.

## Testzahlen

Ergebnis von `cargo test --workspace` unter Linux am 31.12.2026 (Version 0.16.1, alle bestanden):

| Crate | bestanden | ignoriert |
|---|---:|---:|
| `tzreewin` | 6 | 0 |
| `tzw-archive` | 76 | 1 |
| `tzw-core` | 1240 | 15 |
| `tzw-sys` | 52 | 0 |
| `tzw-ui` | 314 | 1 |
| **gesamt** | **1688** | **17** |

Ignoriert sind die 13 Mount-Tests aus „Grenzen”, 3 Zeitmessungen mit
200 000 Dateien und 1 Test, der eine 8,6-GB-Sparse-Datei braucht (H19). Die
13 Mount-Tests liefen am selben Tag mit `unshare -rm` und bestanden alle; die
3 Zeitmessungen und der 8,6-GB-Test wurden nicht ausgeführt.

Ergebnis von `cargo test --workspace` auf macOS (23.12.2026, Version 0.15.0, alle bestanden),
wie vom macOS-Lauf gemeldet (der Autor nutzt einen Intel- und einen
Apple-Silicon-Mac; es ist nicht festgehalten, auf welchem er lief); es wurde
hier nicht wiederholt oder geprüft, und
es hat keine Zeile für `tzw-sys` (die Zahlen weichen von den Linux-Zahlen ab,
auch weil Linux-only-Tests auf macOS nicht gebaut werden):

| Crate | bestanden | ignoriert |
|---|---:|---:|
| `tzreewin` | 6 | 0 |
| `tzw-archive` | 51 | 0 |
| `tzw-core` | 1138 | 2 |
| `tzw-ui` | 296 | 1 |
| **gesamt** | **1491** | **3** |

Die 3 ignorierten Tests sind Zeitmessungen. Linux-spezifische Tests
(Nicht-UTF-8-Dateinamen auf APFS, `O_PATH`-Race-Tests, `renameat2
RENAME_EXCHANGE`, `SIGBUS`-bei-Truncation) sind mit
`#[cfg(target_os = "linux")]` abgeschirmt; macOS-spezifische Tests für
Mach-O-Erkennung und Terminal.app wurden hinzugefügt.
