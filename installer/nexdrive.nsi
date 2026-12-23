; NexDrive installer. Called by tools\release.ps1:
;   makensis /INPUTCHARSET UTF8 /DVERSION=0.2.1 /DEXE=...\NexDrive.exe /DOUT=...\NexDrive-Setup.exe installer\nexdrive.nsi
; Installs for the current user only, so no administrator rights are needed.
; The app updates itself with "/S /UPDATE": silent, and NexDrive is opened again afterwards.
Unicode true
ManifestDPIAware true
ManifestSupportedOS all
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include x64.nsh
!include WinVer.nsh
!include FileFunc.nsh

; The app's window class (app/src/win.rs); override it to test the installer without touching a running app.
!ifndef WNDCLASS
  !define WNDCLASS "NexDriveWindow"
!endif
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\NexDrive"

Name "NexDrive"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\NexDrive"
InstallDirRegKey HKCU "Software\NexDrive" "InstallDir"
BrandingText "NexDrive ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=0 "ProductName" "NexDrive"
VIAddVersionKey /LANG=0 "FileDescription" "NexDrive Setup"
VIAddVersionKey /LANG=0 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=0 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=0 "LegalCopyright" "Apache License 2.0"

!define MUI_ICON "..\assets\nexdrive.ico"
!define MUI_UNICON "..\assets\nexdrive.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\NexDrive.exe"
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_LANGDLL_REGISTRY_ROOT HKCU
!define MUI_LANGDLL_REGISTRY_KEY "Software\NexDrive"
!define MUI_LANGDLL_REGISTRY_VALUENAME "SetupLanguage"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; NSIS follows the Windows language and falls back to the first one listed, so English comes first.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Vietnamese"

LangString S_APP ${LANG_VIETNAMESE} "NexDrive (bắt buộc)"
LangString S_APP ${LANG_ENGLISH} "NexDrive (required)"
LangString S_DESK ${LANG_VIETNAMESE} "Biểu tượng ngoài màn hình"
LangString S_DESK ${LANG_ENGLISH} "Desktop shortcut"
LangString M_OS ${LANG_VIETNAMESE} "NexDrive cần Windows 10 hoặc 11 bản 64-bit."
LangString M_OS ${LANG_ENGLISH} "NexDrive needs 64-bit Windows 10 or 11."
LangString M_RUN ${LANG_VIETNAMESE} "NexDrive đang mở. Bấm OK để đóng và tiếp tục. File đang truyền dở sẽ chạy tiếp khi bạn mở lại app."
LangString M_RUN ${LANG_ENGLISH} "NexDrive is running. Click OK to close it and continue. Unfinished transfers resume when you reopen the app."
LangString M_STUCK ${LANG_VIETNAMESE} "NexDrive chưa đóng được. Hãy tự đóng app rồi thử lại."
LangString M_STUCK ${LANG_ENGLISH} "NexDrive could not be closed. Please close it and try again."
LangString M_DATA ${LANG_VIETNAMESE} "Xoá luôn phiên đăng nhập và dữ liệu NexDrive trên máy này?$\r$\n$\r$\nFile đã tải lên Telegram vẫn còn nguyên. File đang tải lên dở sẽ phải tải lại. Chọn Không nếu bạn định cài lại."
LangString M_DATA ${LANG_ENGLISH} "Also delete the NexDrive sign-in and data on this PC?$\r$\n$\r$\nFiles already on Telegram are not affected. Unfinished uploads will have to start over. Choose No if you plan to reinstall."

Var UPDATE

; Closes a running app through its main window so it can save its state.
; A bare WM_CLOSE quits even when the app is set to stay in the tray.
!macro CLOSE_APP un
Function ${un}CloseApp
  FindWindow $0 "${WNDCLASS}"
  StrCmp $0 0 done
  MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(M_RUN)" /SD IDOK IDOK close
  Abort
close:
  StrCpy $1 0
loop:
  FindWindow $0 "${WNDCLASS}"
  StrCmp $0 0 closed
  IntCmp $1 40 stuck 0 stuck
  System::Call 'user32::PostMessageW(p r0, i 0x10, p 0, p 0)'
  Sleep 250
  IntOp $1 $1 + 1
  Goto loop
stuck:
  MessageBox MB_OK|MB_ICONSTOP "$(M_STUCK)" /SD IDOK
  Abort
closed:
  ; The window disappears first; the process exits up to about 1 second later.
  Sleep 1500
done:
FunctionEnd
!macroend
!insertmacro CLOSE_APP ""
!insertmacro CLOSE_APP "un."

Function .onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${If} ${Errors}
    StrCpy $UPDATE 0
  ${Else}
    StrCpy $UPDATE 1
  ${EndIf}
  !insertmacro MUI_LANGDLL_DISPLAY
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(M_OS)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ${If} $UPDATE == 1
    Exec '"$INSTDIR\NexDrive.exe"'
  ${EndIf}
FunctionEnd

; A failed update must not leave the user without the app they had open.
Function .onInstFailed
  ${If} $UPDATE == 1
  ${AndIf} ${FileExists} "$INSTDIR\NexDrive.exe"
    Exec '"$INSTDIR\NexDrive.exe"'
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

Section "$(S_APP)" SEC_APP
  SectionIn RO
  Call CloseApp
  SetOutPath "$INSTDIR"
  File "/oname=NexDrive.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\NexDrive.lnk" "$INSTDIR\NexDrive.exe"

  WriteRegStr HKCU "Software\NexDrive" "InstallDir" "$INSTDIR"
  ; The app reads this value on first launch (app/src/win.rs).
  WriteRegStr HKCU "Software\NexDrive" "SetupLanguage" $LANGUAGE
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "NexDrive"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\NexDrive.exe"
  WriteRegStr HKCU "${UNKEY}" "Publisher" "NexDrive"
  WriteRegStr HKCU "${UNKEY}" "URLInfoAbout" "https://github.com/tuancris/nex-drive"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNKEY}" "EstimatedSize" $0
SectionEnd

Section "$(S_DESK)" SEC_DESK
  ; An update does not bring back a shortcut the user removed.
  ${If} $UPDATE == 0
  ${OrIf} ${FileExists} "$DESKTOP\NexDrive.lnk"
    CreateShortcut "$DESKTOP\NexDrive.lnk" "$INSTDIR\NexDrive.exe"
  ${EndIf}
SectionEnd

Section "Uninstall"
  Call un.CloseApp
  ; Remove only what the installer created; keep the folder if it contains other files.
  Delete "$INSTDIR\NexDrive.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\NexDrive.lnk"
  Delete "$DESKTOP\NexDrive.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "NexDrive"
  DeleteRegKey HKCU "${UNKEY}"
  DeleteRegKey HKCU "Software\NexDrive"
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(M_DATA)" /SD IDNO IDNO keep
  RMDir /r "$LOCALAPPDATA\NexDrive"
keep:
SectionEnd
