; The Windows setup program (docs/phase3/windows-package.md). Built by
; scripts/packaging/windows.sh, which defines VERSION, NUMERIC_VERSION, STAGE,
; HELPER, ICON, SIDE_BITMAP, OUTFILE, SIZE_KB and FILES (the generated install and
; uninstall lists), and SIGN for a signed release: the program that signs the file it is given.
;
; Per user, never elevated. Options:
;   /S                silent
;   /D=FOLDER         where to install (last, without quotes)
;   /DESKTOP=0|1      desktop shortcut   (default: as installed before, else 0)
;   /ADDPATH=0|1      `iwannaread` on the user's PATH (the same default)
;   /NORUNTIMECHECK   install though Microsoft's Visual C++ runtime is missing
; Exit codes: 0 done, 1 cancelled, 2 failed, 3 the Visual C++ runtime is
; missing (silent; nothing changed), 4 the running app could not be closed
; (nothing changed), 5 this Windows is too old or not 64-bit.
; Uninstaller: /S keeps settings and models, /REMOVEDATA removes them too.

Unicode true
ManifestDPIAware true
ManifestSupportedOS all
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include WinVer.nsh
!include WinMessages.nsh
!include x64.nsh

!define APP_ID com.lightningstudiosoft.iwannaread
!define PUBLISHER "Lightning Studio LLC"
!define HOME https://github.com/Lightning-Studio-Soft/iwannaread
!define RUNTIME_URL https://aka.ms/vc14/vc_redist.x64.exe
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"

Name iwannaread
OutFile "${OUTFILE}"
!ifdef SIGN
  !uninstfinalize '"${SIGN}" "%1"' = 0
  !finalize '"${SIGN}" "%1"' = 0
!endif
InstallDir "$LOCALAPPDATA\Programs\iwannaread"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" InstallLocation
BrandingText "iwannaread ${VERSION}"

VIProductVersion "${NUMERIC_VERSION}"
VIFileVersion "${NUMERIC_VERSION}"
VIAddVersionKey ProductName iwannaread
VIAddVersionKey CompanyName "${PUBLISHER}"
VIAddVersionKey FileDescription "iwannaread setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "Copyright © 2026 Lightning Studio LLC. GPL-3.0-or-later."

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDE_BITMAP}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION StartApp
!define MUI_FINISHPAGE_RUN_TEXT "Start iwannaread"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE English

; InstallFiles and UninstallFiles: every staged file by name.

; InstallFiles and UninstallFiles: every staged file by name.
!include "${FILES}"

Var OldDir
Var OldDesktop ; 1: the installed version made the desktop shortcut
Var RemoveData

; Runs the helper with ARGS: its exit code in $0, what it said in $1.
!macro Helper ARGS
  nsExec::ExecToStack '"$PLUGINSDIR\helper.exe" ${ARGS}'
  Pop $0
  Pop $1
!macroend
!macro CarryHelper
  InitPluginsDir
  File "/oname=$PLUGINSDIR\helper.exe" "${HELPER}"
!macroend

; Ends the app running from DIR, with the user's yes when there is one to ask.
; Nothing has been changed when this gives up.
!macro CloseApp DIR
  !insertmacro Helper 'running "${DIR}"'
  ${If} $0 == 1
    ${IfNot} ${Silent}
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "iwannaread is running. It has to close first." IDOK +3
        SetErrorLevel 1
        Quit
    ${EndIf}
    DetailPrint "Closing iwannaread"
    !insertmacro Helper 'close "${DIR}" --force'
  ${EndIf}
  ${If} $0 != 0
    DetailPrint "iwannaread could not be closed: $1"
    MessageBox MB_OK|MB_ICONSTOP "iwannaread could not be closed. Quit it, then try again. Nothing was changed." /SD IDOK
    SetErrorLevel 4
    Quit
  ${EndIf}
!macroend

!macro Fail TEXT
  DetailPrint "${TEXT}"
  MessageBox MB_OK|MB_ICONSTOP "${TEXT}" /SD IDOK
  SetErrorLevel 2
  Abort "${TEXT}"
!macroend

Section "iwannaread" SecApp
  SectionIn RO
  !insertmacro CloseApp "$INSTDIR"
  ; The installed version takes itself out, so a file a newer version no
  ; longer has does not stay behind. /UPGRADE keeps its shortcuts (and the
  ; user's pins to them); settings and models are never touched here.
  ${If} $OldDir != ""
  ${AndIf} ${FileExists} "$OldDir\uninstall.exe"
    ${If} $OldDir != $INSTDIR
      !insertmacro CloseApp "$OldDir"
    ${EndIf}
    DetailPrint "Removing the installed version"
    ; _?= runs it in place, so ExecWait really waits; it then cannot delete itself.
    ClearErrors
    ExecWait '"$OldDir\uninstall.exe" /S /UPGRADE _?=$OldDir' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      !insertmacro Fail "The installed version could not be removed."
    ${EndIf}
    Delete "$OldDir\uninstall.exe"
    ${If} $OldDir != $INSTDIR
      RMDir "$OldDir"
    ${EndIf}
  ${EndIf}

  ClearErrors
  !insertmacro InstallFiles
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  ${If} ${Errors}
    !insertmacro Fail "The files could not be written to $INSTDIR."
  ${EndIf}

  ; The shortcuts' working folder: the user's, so the app never holds its own folder open.
  SetOutPath "$PROFILE"
  CreateShortcut "$SMPROGRAMS\iwannaread.lnk" "$INSTDIR\iwannaread-start.exe" "" "$INSTDIR\iwannaread.exe" 0 SW_SHOWNORMAL "" "Translate games and manga on your screen"

  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayName iwannaread
  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayVersion "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" Publisher "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayIcon "$INSTDIR\iwannaread.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" UninstallString '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" URLInfoAbout "${HOME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" HelpLink "${HOME}/issues"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" EstimatedSize ${SIZE_KB}
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" NoModify 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" NoRepair 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" DesktopShortcut 0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" OnPath 0
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  SetOutPath "$PROFILE"
  CreateShortcut "$DESKTOP\iwannaread.lnk" "$INSTDIR\iwannaread-start.exe" "" "$INSTDIR\iwannaread.exe" 0 SW_SHOWNORMAL "" "Translate games and manga on your screen"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" DesktopShortcut 1
SectionEnd

Section /o "The iwannaread command in terminals (PATH)" SecPath
  !insertmacro Helper 'path-add "$INSTDIR"'
  ${If} $0 == 0
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" OnPath 1
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
  ${Else}
    ; Not worth failing the installation for.
    DetailPrint "PATH was not changed: $1"
    MessageBox MB_OK|MB_ICONEXCLAMATION "iwannaread is installed, but not on PATH: $1" /SD IDOK
  ${EndIf}
SectionEnd

; An upgrade that no longer wants the desktop shortcut: /UPGRADE kept it.
Section "-tidy"
  ${If} $OldDesktop == 1
  ${AndIfNot} ${SectionIsSelected} ${SecDesktop}
    Delete "$DESKTOP\iwannaread.lnk"
  ${EndIf}
SectionEnd

Function StartApp
  Exec '"$INSTDIR\iwannaread-start.exe"'
FunctionEnd

; Ticks SECTION when the option OPTION says 1, or says nothing and the
; installed version had it (VALUE in its registry key).
!macro Choose SECTION OPTION VALUE
  ReadRegDWORD $1 HKCU "${UNINSTALL_KEY}" ${VALUE}
  ClearErrors
  ${GetOptions} $R0 "${OPTION}" $2
  ${IfNot} ${Errors}
    StrCpy $1 $2
  ${EndIf}
  ${If} $1 == 1
    !insertmacro SelectSection ${SECTION}
  ${Else}
    !insertmacro UnselectSection ${SECTION}
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "iwannaread needs 64-bit Windows 10 or 11." /SD IDOK
    SetErrorLevel 5
    Quit
  ${EndIf}
  !insertmacro CarryHelper
  ReadRegStr $OldDir HKCU "${UNINSTALL_KEY}" InstallLocation
  ReadRegDWORD $OldDesktop HKCU "${UNINSTALL_KEY}" DesktopShortcut
  ${GetParameters} $R0
  !insertmacro Choose ${SecDesktop} "/DESKTOP=" DesktopShortcut
  !insertmacro Choose ${SecPath} "/ADDPATH=" OnPath

  ClearErrors
  ${GetOptions} $R0 "/NORUNTIMECHECK" $1
  ${IfNot} ${Errors}
    Return
  ${EndIf}
  ; Microsoft's runtime is not in this package: the GPL does not allow
  ; shipping it with the app (docs/phase3/windows-package.md).
  runtime:
  !insertmacro Helper 'vc-runtime'
  ${If} $0 == 1
    ${If} ${Silent}
      SetErrorLevel 3
      Quit
    ${EndIf}
    MessageBox MB_YESNOCANCEL|MB_ICONEXCLAMATION "iwannaread needs Microsoft's Visual C++ runtime, and this PC has none or an old one. Microsoft's installer adds it (Windows asks for permission once).$\n$\nOpen Microsoft's download now? No continues without it; iwannaread will not start until it is there." IDYES fetch IDNO without
      SetErrorLevel 1
      Quit
    fetch:
      ExecShell open "${RUNTIME_URL}"
      MessageBox MB_RETRYCANCEL|MB_ICONINFORMATION "Run vc_redist.x64.exe from your downloads. When it has finished, click Retry." IDRETRY runtime
      SetErrorLevel 1
      Quit
    without:
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro CarryHelper
  StrCpy $RemoveData 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/REMOVEDATA" $1
  ${IfNot} ${Errors}
    StrCpy $RemoveData 1
  ${EndIf}
FunctionEnd

Section Uninstall
  !insertmacro CloseApp "$INSTDIR"
  ${If} $RemoveData == 0
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove your settings, glossaries, translation history, saved keys and the downloaded models?$\n$\nNo keeps them for the next time you install iwannaread." /SD IDNO IDNO +2
      StrCpy $RemoveData 1
  ${EndIf}

  !insertmacro Helper 'path-remove "$INSTDIR"'
  ${If} $0 != 0
    DetailPrint "PATH was not changed: $1"
  ${EndIf}
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000

  ; Only what setup put there: the folder can be one that has other files.
  SetOutPath "$TEMP"
  ClearErrors
  !insertmacro UninstallFiles
  ${If} ${Errors}
    SetErrorLevel 2
    Abort "Some files could not be removed from $INSTDIR."
  ${EndIf}

  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPGRADE" $1
  ${If} ${Errors}
    Delete "$SMPROGRAMS\iwannaread.lnk"
    Delete "$DESKTOP\iwannaread.lnk"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL_KEY}"

  ${If} $RemoveData == 1
    !insertmacro Helper 'remove-data'
    ${If} $0 != 0
      DetailPrint "$1"
      MessageBox MB_OK|MB_ICONEXCLAMATION "Some of your iwannaread data could not be removed:$\n$1" /SD IDOK
      SetErrorLevel 2
    ${EndIf}
  ${EndIf}
SectionEnd

