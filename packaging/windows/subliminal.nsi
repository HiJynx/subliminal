; Subliminal installer for Windows (NSIS 3).
; Build: makensis /DVERSION=0.1.0 /DSRCDIR=<repo root> /DEXE=<path to subliminal.exe> /DOUTDIR=<dir> subliminal.nsi
; Installs per user into %LOCALAPPDATA%\Programs\Subliminal, so no administrator rights are needed.

Unicode true
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef SRCDIR
  !define SRCDIR "..\.."
!endif
!ifndef EXE
  !define EXE "${SRCDIR}\target\release\subliminal.exe"
!endif
!ifndef OUTDIR
  !define OUTDIR "${SRCDIR}\dist"
!endif

!define APPNAME "Subliminal"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}"

Name "${APPNAME}"
OutFile "${OUTDIR}\Subliminal-${VERSION}-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\${APPNAME}"
InstallDirRegKey HKCU "Software\${APPNAME}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APPNAME} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "FileDescription" "${APPNAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Subliminal contributors (MIT OR Apache-2.0)"

!include "MUI2.nsh"
!include "x64.nsh"

!define MUI_ICON "${SRCDIR}\assets\icons\subliminal.ico"
!define MUI_UNICON "${SRCDIR}\assets\icons\subliminal.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\subliminal.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch Subliminal"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${SRCDIR}\LICENSE-MIT"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Subliminal requires 64-bit Windows."
    Abort
  ${EndIf}
FunctionEnd

Section "Subliminal (required)" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "/oname=subliminal.exe" "${EXE}"
  File "/oname=subliminal.ico" "${SRCDIR}\assets\icons\subliminal.ico"
  File "/oname=LICENSE-MIT.txt" "${SRCDIR}\LICENSE-MIT"
  File "/oname=LICENSE-APACHE.txt" "${SRCDIR}\LICENSE-APACHE"
  File "/oname=README.md" "${SRCDIR}\README.md"
  File "/oname=PLUGINS.md" "${SRCDIR}\docs\PLUGINS.md"
  File "/oname=THIRD-PARTY-NOTICES.md" "${SRCDIR}\THIRD-PARTY-NOTICES.md"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\${APPNAME}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "Subliminal contributors"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\subliminal.exe"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  SectionGetSize ${SecMain} $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" $0

  ; Register as an "Open with" choice for files.
  WriteRegStr HKCU "Software\Classes\Applications\subliminal.exe\shell\open\command" "" '"$INSTDIR\subliminal.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\Applications\subliminal.exe" "FriendlyAppName" "${APPNAME}"
SectionEnd

Section "Start Menu shortcut" SecStartMenu
  CreateShortcut "$SMPROGRAMS\${APPNAME}.lnk" "$INSTDIR\subliminal.exe" "" "$INSTDIR\subliminal.exe" 0
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\subliminal.exe" "" "$INSTDIR\subliminal.exe" 0
SectionEnd

Section "Add $\"Open with Subliminal$\" to the Explorer context menu" SecContext
  WriteRegStr HKCU "Software\Classes\*\shell\Subliminal" "" "Open with Subliminal"
  WriteRegStr HKCU "Software\Classes\*\shell\Subliminal" "Icon" '"$INSTDIR\subliminal.exe"'
  WriteRegStr HKCU "Software\Classes\*\shell\Subliminal\command" "" '"$INSTDIR\subliminal.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\Directory\shell\Subliminal" "" "Open with Subliminal"
  WriteRegStr HKCU "Software\Classes\Directory\shell\Subliminal" "Icon" '"$INSTDIR\subliminal.exe"'
  WriteRegStr HKCU "Software\Classes\Directory\shell\Subliminal\command" "" '"$INSTDIR\subliminal.exe" "%1"'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "The Subliminal editor."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartMenu} "Add Subliminal to the Start Menu."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Put a Subliminal shortcut on the desktop."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecContext} "Right-click any file or folder to open it in Subliminal."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  Delete "$INSTDIR\subliminal.exe"
  Delete "$INSTDIR\subliminal.ico"
  Delete "$INSTDIR\LICENSE-MIT.txt"
  Delete "$INSTDIR\LICENSE-APACHE.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\PLUGINS.md"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APPNAME}.lnk"
  Delete "$DESKTOP\${APPNAME}.lnk"

  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey HKCU "Software\${APPNAME}"
  DeleteRegKey HKCU "Software\Classes\Applications\subliminal.exe"
  DeleteRegKey HKCU "Software\Classes\*\shell\Subliminal"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\Subliminal"
  ; User settings in %APPDATA%\Subliminal are kept on purpose.
SectionEnd
