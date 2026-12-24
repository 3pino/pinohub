; Unit test for hooks.nsh string helpers (PINOHUB_FIND / PINOHUB_REMOVE / PINOHUB_LEN_OK).
; Does not touch the registry. Writes cli-path-results.txt next to the exe.
; Runs in .onInit and calls Quit (sections are not executed in silent CI runs).
Unicode true
Name "cli-path harness"
OutFile "cli-path-harness.exe"
RequestExecutionLevel user
SilentInstall silent
InstallDir "$TEMP\pinohub-cli-path-harness"
!include "LogicLib.nsh"
Var UpdateMode
!include "${__FILEDIR__}\..\..\app\src-tauri\windows\hooks.nsh"

!define /math HARNESS_PATHMAX_PLUS1 ${PINOHUB_PATH_MAX} + 1
!define /math HARNESS_LIMIT_M1 ${NSIS_MAX_STRLEN} - 1

Function .onInit
  ClearErrors
  FileOpen $0 "$EXEDIR\cli-path-results.txt" w
  IfErrors pinohub_open_failed pinohub_open_ok
  pinohub_open_failed:
  SetErrorLevel 3
  Quit
  pinohub_open_ok:
  FileWrite $0 "started|1$\r$\n"

  !insertmacro PINOHUB_FIND "A;B;C" "B" $2 f01
  FileWrite $0 "find|A;B;C|B|$2$\r$\n"
  !insertmacro PINOHUB_FIND "A;B;C" "BC" $2 f02
  FileWrite $0 "find|A;B;C|BC|$2$\r$\n"
  !insertmacro PINOHUB_FIND "A;BC" "B" $2 f03
  FileWrite $0 "find|A;BC|B|$2$\r$\n"
  !insertmacro PINOHUB_FIND "B" "B" $2 f04
  FileWrite $0 "find|B|B|$2$\r$\n"
  !insertmacro PINOHUB_FIND "A;B" "A" $2 f05
  FileWrite $0 "find|A;B|A|$2$\r$\n"
  !insertmacro PINOHUB_FIND "A;B" "C" $2 f06
  FileWrite $0 "find|A;B|C|$2$\r$\n"
  !insertmacro PINOHUB_FIND "" "X" $2 f07
  FileWrite $0 "find||X|$2$\r$\n"

  !insertmacro PINOHUB_REMOVE "A;B;C" "B" $3 r01
  FileWrite $0 "remove|A;B;C|B|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "B" "B" $3 r02
  FileWrite $0 "remove|B|B|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "A;B" "A" $3 r03
  FileWrite $0 "remove|A;B|A|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "A;B" "B" $3 r04
  FileWrite $0 "remove|A;B|B|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "A;E;B;E" "E" $3 r05
  FileWrite $0 "remove|A;E;B;E|E|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "E;E" "E" $3 r06
  FileWrite $0 "remove|E;E|E|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "ABC" "B" $3 r07
  FileWrite $0 "remove|ABC|B|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "A;BC;D" "B" $3 r08
  FileWrite $0 "remove|A;BC;D|B|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "A;B" "C" $3 r09
  FileWrite $0 "remove|A;B|C|[$3]$\r$\n"
  !insertmacro PINOHUB_REMOVE "E;A;E" "E" $3 r10
  FileWrite $0 "remove|E;A;E|E|[$3]$\r$\n"

  FileWrite $0 "limit|${NSIS_MAX_STRLEN}$\r$\n"
  FileWrite $0 "pathmax|${PINOHUB_PATH_MAX}$\r$\n"
  StrCpy $1 "0123456789012345678901234567890123456789"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrCpy $1 "$1$1"
  StrLen $4 $1
  FileWrite $0 "concat|$4$\r$\n"

  StrCpy $5 $1 100
  !insertmacro PINOHUB_LEN_OK $5 $6 g01
  StrLen $7 $5
  FileWrite $0 "guard|$7|$6$\r$\n"
  StrCpy $5 $1 ${PINOHUB_PATH_MAX}
  !insertmacro PINOHUB_LEN_OK $5 $6 g02
  StrLen $7 $5
  FileWrite $0 "guard|$7|$6$\r$\n"
  StrCpy $5 $1 ${HARNESS_PATHMAX_PLUS1}
  !insertmacro PINOHUB_LEN_OK $5 $6 g03
  StrLen $7 $5
  FileWrite $0 "guard|$7|$6$\r$\n"
  StrCpy $5 $1 ${HARNESS_LIMIT_M1}
  !insertmacro PINOHUB_LEN_OK $5 $6 g04
  StrLen $7 $5
  FileWrite $0 "guard|$7|$6$\r$\n"

  FileClose $0

  ; Reference $UpdateMode before Quit so /WX does not flag it as unused.
  StrCpy $UpdateMode 0

  ; Compile-check all three installer hooks without running them.
  Quit
  !insertmacro NSIS_HOOK_PREINSTALL
  !insertmacro NSIS_HOOK_POSTINSTALL
  !insertmacro NSIS_HOOK_PREUNINSTALL
FunctionEnd

Section
SectionEnd
