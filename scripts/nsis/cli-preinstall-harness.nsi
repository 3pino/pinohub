; Runtime harness for NSIS_HOOK_PREINSTALL (invoked by test-preinstall.ps1 with /D=<dir>).
Unicode true
Name "cli-preinstall harness"
OutFile "cli-preinstall-harness.exe"
RequestExecutionLevel user
SilentInstall silent
InstallDir "$TEMP\pinohub-cli-preinstall-harness"
!include "LogicLib.nsh"
Var UpdateMode
!define MAINBINARYNAME "pinohub-app"
!define PRODUCTNAME "pinohub"
!include "${__FILEDIR__}\..\..\app\src-tauri\windows\hooks.nsh"

; The Tauri template's macro, which ends the app. Here it writes down what it was asked to end, and whether the core
; was still running then.
!macro CheckIfAppIsRunning executablePath productName
  StrCpy $8 "core-running"
  ClearErrors
  FileOpen $9 "$INSTDIR\pinohub-core.exe" a
  ${IfNot} ${Errors}
    FileClose $9
    StrCpy $8 "core-ended"
  ${EndIf}
  FileOpen $9 "$INSTDIR\app-check.txt" w
  FileWrite $9 "${executablePath}|$8"
  FileClose $9
  ClearErrors
!macroend

Function .onInit
  ClearErrors
  !insertmacro NSIS_HOOK_PREINSTALL
  ; The part of the post-install hook that deletes the old CLI name (the rest runs the new CLI).
  !insertmacro PINOHUB_REMOVE_OLD_CLI
  ${If} ${Errors}
    StrCpy $1 "1"
  ${Else}
    StrCpy $1 "0"
  ${EndIf}
  IfRebootFlag preinstall_reboot_yes preinstall_reboot_no
  preinstall_reboot_yes:
  StrCpy $2 "1"
  Goto preinstall_reboot_done
  preinstall_reboot_no:
  StrCpy $2 "0"
  preinstall_reboot_done:

  ClearErrors
  FileOpen $0 "$INSTDIR\preinstall-results.txt" w
  IfErrors preinstall_open_failed preinstall_open_ok
  preinstall_open_failed:
  SetErrorLevel 3
  Quit
  preinstall_open_ok:
  FileWrite $0 "errors|$1$\r$\n"
  FileWrite $0 "reboot|$2$\r$\n"
  FileClose $0

  ; Reference $UpdateMode before Quit so /WX does not flag it as unused.
  StrCpy $UpdateMode 0
  SetErrorLevel 0
  Quit

  ; Compile-check the other hooks without running them.
  !insertmacro NSIS_HOOK_POSTINSTALL
  !insertmacro NSIS_HOOK_PREUNINSTALL
FunctionEnd

Section
SectionEnd
