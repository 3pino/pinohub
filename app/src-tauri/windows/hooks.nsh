; NSIS hooks (Tauri's `installerHooks`).
;
; 1. Pre-install: if `pinohub.exe` (CLI) is running during an install/update, rename it on the
;    same volume so extracting the new binary succeeds, then copy it back so cancelling the
;    installer keeps `pinohub.exe` in place. Remove the renamed copy without `/REBOOTOK` so
;    manual updates do not prompt for a reboot; any locked copy is cleaned up next time.
; 2. Post-install / pre-uninstall: add/remove `$INSTDIR` on the user's PATH using the same
;    length-checked RegQueryValueExW logic as Disnans (`cli-path.nsh`), so an over-long or
;    unreadable PATH is never truncated or overwritten.
; 3. Pre-uninstall (real uninstall only, `$UpdateMode <> 1`): remove the elevated tailnet core
;    scheduled tasks and `%ProgramData%\Pinohub\core` after UAC approval.
;
; `$$` is a literal `$` for NSIS; the PowerShell script is one line, single quotes only.

!define PINOHUB_CLI_MARK "Software\pinohub-cli-path"

!ifndef NSIS_MAX_STRLEN
  !define NSIS_MAX_STRLEN 1024
!endif
!define /math PINOHUB_PATH_MAX ${NSIS_MAX_STRLEN} - 200
!if ${PINOHUB_PATH_MAX} >= ${NSIS_MAX_STRLEN}
  !error "PINOHUB_PATH_MAX must be smaller than NSIS_MAX_STRLEN"
!endif

; Sets Result to 1 when Str length <= PINOHUB_PATH_MAX, otherwise 0. Clobbers $R3.
!macro PINOHUB_LEN_OK Str Result Id
  StrLen $R3 ${Str}
  IntCmp $R3 ${PINOHUB_PATH_MAX} ${Id}_ok ${Id}_ok ${Id}_ng
  ${Id}_ng:
  StrCpy ${Result} 0
  Goto ${Id}_end
  ${Id}_ok:
  StrCpy ${Result} 1
  ${Id}_end:
!macroend

; Queries HKCU\Environment\Path length without reading its value. Clobbers $0-$4.
;   -1: missing (ERROR_FILE_NOT_FOUND)
;   -2: unreadable (open/query error)
;   >=0: character count excluding trailing NUL
!macro PINOHUB_PATH_LEN Out Id
  System::Call 'advapi32::RegOpenKeyExW(i 0x80000001, t "Environment", i 0, i 0x20019, *i .r0) i .r1'
  IntCmp $1 0 ${Id}_open_ok ${Id}_error ${Id}_error
  ${Id}_open_ok:
  System::Call 'advapi32::RegQueryValueExW(i $0, t "Path", i 0, *i .r2, i 0, *i .r3) i .r4'
  System::Call 'advapi32::RegCloseKey(i $0)'
  IntCmp $4 0 ${Id}_have ${Id}_not_ok ${Id}_error
  ${Id}_not_ok:
  IntCmp $4 2 ${Id}_missing ${Id}_error ${Id}_error
  ${Id}_have:
  IntCmp $3 1 ${Id}_zero ${Id}_zero ${Id}_chars
  ${Id}_chars:
  IntOp $3 $3 / 2
  IntOp ${Out} $3 - 1
  Goto ${Id}_end
  ${Id}_zero:
  StrCpy ${Out} 0
  Goto ${Id}_end
  ${Id}_missing:
  StrCpy ${Out} -1
  Goto ${Id}_end
  ${Id}_error:
  StrCpy ${Out} -2
  ${Id}_end:
!macroend

; Sets Result to 1 if semicolon-separated List contains exact Entry, else 0.
!macro PINOHUB_FIND List Entry Result Id
  StrCpy $R8 ";${List};"
  StrCpy $R9 ";${Entry};"
  StrLen $R7 $R9
  StrCpy ${Result} 0
  StrCpy $R5 0
  ${Id}_scan:
  StrLen $R6 $R8
  IntOp $R4 $R5 + $R7
  IntCmp $R4 $R6 ${Id}_try ${Id}_try ${Id}_end
  ${Id}_try:
  StrCpy $R3 $R8 $R7 $R5
  StrCmp $R3 $R9 ${Id}_hit ${Id}_next
  ${Id}_next:
  IntOp $R5 $R5 + 1
  Goto ${Id}_scan
  ${Id}_hit:
  StrCpy ${Result} 1
  ${Id}_end:
!macroend

; Removes one exact occurrence of Entry from semicolon-separated List into Out.
!macro PINOHUB_REMOVE List Entry Out Id
  StrCpy $R8 ";${List};"
  StrCpy $R9 ";${Entry};"
  StrLen $R7 $R9
  StrCpy $R5 0
  ${Id}_scan:
  StrLen $R6 $R8
  IntOp $R4 $R5 + $R7
  IntCmp $R4 $R6 ${Id}_try ${Id}_try ${Id}_out
  ${Id}_try:
  StrCpy $R3 $R8 $R7 $R5
  StrCmp $R3 $R9 ${Id}_cut ${Id}_skip
  ${Id}_cut:
  IntCmp $R5 0 ${Id}_left_empty ${Id}_left_empty ${Id}_left_copy
  ${Id}_left_empty:
  StrCpy $R3 ""
  Goto ${Id}_right
  ${Id}_left_copy:
  StrCpy $R3 $R8 $R5
  ${Id}_right:
  IntOp $R4 $R4 - 1
  IntOp $R6 $R6 - $R4
  StrCpy $R4 $R8 $R6 $R4
  StrCpy $R8 "$R3$R4"
  Goto ${Id}_out
  ${Id}_skip:
  IntOp $R5 $R5 + 1
  Goto ${Id}_scan
  ${Id}_out:
  StrLen $R6 $R8
  IntOp $R4 $R6 - 2
  IntCmp $R4 0 ${Id}_empty ${Id}_empty ${Id}_inner
  ${Id}_inner:
  StrCpy ${Out} $R8 $R4 1
  Goto ${Id}_end
  ${Id}_empty:
  StrCpy ${Out} ""
  ${Id}_end:
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Clean up stale renamed CLI files from prior updates when no longer locked.
  Delete "$INSTDIR\pinohub.exe.old"
  Delete "$INSTDIR\pinohub.exe.old.*"
  ${If} ${FileExists} "$INSTDIR\pinohub.exe"
    StrCpy $R0 "$INSTDIR\pinohub.exe.old"
    ClearErrors
    Rename "$INSTDIR\pinohub.exe" "$R0"
    ${If} ${Errors}
      System::Call 'kernel32::GetTickCount() i .r0'
      StrCpy $R0 "$INSTDIR\pinohub.exe.old.$0.$HWNDPARENT"
      ClearErrors
      Rename "$INSTDIR\pinohub.exe" "$R0"
    ${EndIf}
    ${IfNot} ${Errors}
      ; Restore the original path via CopyFileW (exact file target) so cancelling after this
      ; hook keeps pinohub.exe; the copy is unlocked and can be overwritten by extraction.
      StrCpy $0 "$R0"
      StrCpy $1 "$INSTDIR\pinohub.exe"
      System::Call 'kernel32::CopyFileW(w r0, w r1, i 0) i .r2'
      ${If} $2 != 0
        ; No /REBOOTOK: a running copy stays until the next update or uninstall instead of
        ; setting the reboot flag.
        Delete "$R0"
      ${Else}
        DetailPrint "CLI を元の名前に戻せませんでした（更新は続けます）"
      ${EndIf}
      ClearErrors
    ${EndIf}
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $R1 0
  !insertmacro PINOHUB_PATH_LEN $R2 pinohub_pi_len
  IntCmp $R2 -1 pinohub_pi_missing pinohub_pi_not_missing pinohub_pi_not_missing
  pinohub_pi_not_missing:
  IntCmp $R2 -2 pinohub_pi_too_long pinohub_pi_size_ok pinohub_pi_size_ok
  pinohub_pi_size_ok:
  IntCmp $R2 ${PINOHUB_PATH_MAX} pinohub_pi_read pinohub_pi_read pinohub_pi_too_long
  pinohub_pi_read:
  ClearErrors
  ReadRegStr $R0 HKCU "Environment" "Path"
  IfErrors pinohub_pi_too_long pinohub_pi_read_ok
  pinohub_pi_read_ok:
  StrLen $R3 $R0
  IntCmp $R3 $R2 pinohub_pi_have pinohub_pi_too_long pinohub_pi_too_long
  pinohub_pi_missing:
  StrCpy $R0 ""
  StrCpy $R1 1
  pinohub_pi_have:
  !insertmacro PINOHUB_LEN_OK $R0 $R2 pinohub_pi_l1
  StrCmp $R2 1 pinohub_pi_l1_pass pinohub_pi_too_long
  pinohub_pi_l1_pass:
  !insertmacro PINOHUB_LEN_OK $INSTDIR $R2 pinohub_pi_l2
  StrCmp $R2 1 pinohub_pi_l2_pass pinohub_pi_too_long
  pinohub_pi_l2_pass:
  !insertmacro PINOHUB_FIND $R0 $INSTDIR $R2 pinohub_pi_f
  StrCmp $R2 1 pinohub_pi_end pinohub_pi_add
  pinohub_pi_add:
  StrLen $R2 $R0
  StrLen $R3 $INSTDIR
  IntOp $R2 $R2 + $R3
  IntOp $R2 $R2 + 1
  IntCmp $R2 ${PINOHUB_PATH_MAX} pinohub_pi_sum_ok pinohub_pi_sum_ok pinohub_pi_too_long
  pinohub_pi_sum_ok:
  StrCmp $R0 "" pinohub_pi_first pinohub_pi_append
  pinohub_pi_first:
  StrCpy $R4 "$INSTDIR"
  Goto pinohub_pi_set
  pinohub_pi_append:
  StrCpy $R4 "$R0;$INSTDIR"
  pinohub_pi_set:
  ClearErrors
  WriteRegExpandStr HKCU "Environment" "Path" "$R4"
  IfErrors pinohub_pi_fail pinohub_pi_wrote
  pinohub_pi_wrote:
  WriteRegStr HKCU "${PINOHUB_CLI_MARK}" "Entry" "$INSTDIR"
  WriteRegStr HKCU "${PINOHUB_CLI_MARK}" "Created" "$R1"
  System::Call 'user32::SendMessageTimeout(i 0xFFFF, i 0x001A, i 0, t "Environment", i 0x0002, i 5000, *i .r9)'
  DetailPrint "CLI の PATH に追加しました: $INSTDIR"
  Goto pinohub_pi_end
  pinohub_pi_too_long:
  DetailPrint "CLI の PATH は変更しませんでした（PATH を取得できない、または長すぎます。上限 ${PINOHUB_PATH_MAX} 文字）。CLI は $INSTDIR にあります。必要なら PATH に手で追加してください"
  Goto pinohub_pi_end
  pinohub_pi_fail:
  DetailPrint "CLI の PATH を書き込めませんでした（変更していません）"
  pinohub_pi_end:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ReadEnvStr $R0 "ProgramData"
    ${If} $R0 != ""
    ${AndIf} ${FileExists} "$R0\Pinohub\core\*.*"
      ClearErrors
      ExecShellWait "runas" "powershell.exe" "-NoProfile -WindowStyle Hidden -Command $\"$$p=Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'Pinohub'; $$d=Join-Path $$p 'core'; $$ErrorActionPreference='SilentlyContinue'; foreach ($$s in @('',' Stop',' Dns')) { $$n='Pinohub Core'+$$s; Stop-ScheduledTask -TaskName $$n; Unregister-ScheduledTask -TaskName $$n -Confirm:$$false }; $$e=Join-Path $$d 'pinohub-core.exe'; Get-Process pinohub-core | Where-Object { $$_.Path -eq $$e } | Stop-Process -Force; $$ErrorActionPreference='Stop'; foreach ($$f in @($$p,$$d)) { if ((Get-Item -LiteralPath $$f -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unsafe setup directory' } }; Start-Sleep -Seconds 2; [IO.Directory]::Delete($$d,$$true)$\"" SW_HIDE
      ${If} ${Errors}
        Abort
      ${EndIf}
    ${EndIf}
    Delete "$INSTDIR\pinohub.exe.old"
    Delete "$INSTDIR\pinohub.exe.old.*"
  ${EndIf}

  ClearErrors
  ReadRegStr $R0 HKCU "${PINOHUB_CLI_MARK}" "Entry"
  IfErrors pinohub_pu_end pinohub_pu_have_mark
  pinohub_pu_have_mark:
  !insertmacro PINOHUB_LEN_OK $R0 $R1 pinohub_pu_l2
  StrCmp $R1 1 pinohub_pu_entry_pass pinohub_pu_too_long
  pinohub_pu_entry_pass:
  !insertmacro PINOHUB_PATH_LEN $R2 pinohub_pu_len
  IntCmp $R2 -1 pinohub_pu_drop pinohub_pu_not_missing pinohub_pu_not_missing
  pinohub_pu_not_missing:
  IntCmp $R2 -2 pinohub_pu_too_long pinohub_pu_size_ok pinohub_pu_size_ok
  pinohub_pu_size_ok:
  IntCmp $R2 ${PINOHUB_PATH_MAX} pinohub_pu_read pinohub_pu_read pinohub_pu_too_long
  pinohub_pu_read:
  ClearErrors
  ReadRegStr $R5 HKCU "Environment" "Path"
  IfErrors pinohub_pu_too_long pinohub_pu_read_ok
  pinohub_pu_read_ok:
  StrLen $R3 $R5
  IntCmp $R3 $R2 pinohub_pu_have_path pinohub_pu_too_long pinohub_pu_too_long
  pinohub_pu_have_path:
  StrCpy $R2 $R5
  !insertmacro PINOHUB_FIND $R2 $R0 $R1 pinohub_pu_f
  StrCmp $R1 1 pinohub_pu_remove pinohub_pu_drop
  pinohub_pu_remove:
  !insertmacro PINOHUB_REMOVE $R2 $R0 $R2 pinohub_pu_r
  StrCmp $R2 "" pinohub_pu_empty pinohub_pu_write
  pinohub_pu_empty:
  ReadRegStr $R1 HKCU "${PINOHUB_CLI_MARK}" "Created"
  StrCmp $R1 "1" pinohub_pu_del pinohub_pu_write
  pinohub_pu_del:
  DeleteRegValue HKCU "Environment" "Path"
  Goto pinohub_pu_finish
  pinohub_pu_write:
  ClearErrors
  WriteRegExpandStr HKCU "Environment" "Path" "$R2"
  IfErrors pinohub_pu_end pinohub_pu_finish
  pinohub_pu_finish:
  DeleteRegKey HKCU "${PINOHUB_CLI_MARK}"
  System::Call 'user32::SendMessageTimeout(i 0xFFFF, i 0x001A, i 0, t "Environment", i 0x0002, i 5000, *i .r9)'
  DetailPrint "CLI の PATH から外しました: $R0"
  Goto pinohub_pu_end
  pinohub_pu_drop:
  DeleteRegKey HKCU "${PINOHUB_CLI_MARK}"
  Goto pinohub_pu_end
  pinohub_pu_too_long:
  DetailPrint "CLI の PATH は外しませんでした（PATH を取得できない、または長すぎます）。印は残しています"
  pinohub_pu_end:
!macroend
