Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef APP_SRC
  !error "APP_SRC must be passed with /DAPP_SRC=..."
!endif
!ifndef OUT_FILE
  !define OUT_FILE "CrossHid-NSH-Setup.exe"
!endif
!ifndef APP_VERSION
  !define APP_VERSION "0.1.0"
!endif

!define APP_NAME "CrossHid NSH"
!define APP_EXE "CrossHid.exe"
!define APP_UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\CrossHidNSH"

Name "${APP_NAME}"
Caption "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\CrossHid NSH"
InstallDirRegKey HKCU "Software\CrossHidNSH" "InstallDir"
Icon "${APP_SRC}\icons\icon.ico"
UninstallIcon "${APP_SRC}\icons\icon.ico"

!include "MUI2.nsh"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Section "安装 CrossHid NSH" SecInstall
  SetOutPath "$INSTDIR"
  File /r "${APP_SRC}\*.*"
  ; Remove the old development binary name from upgrades when it is not running.
  Delete "$INSTDIR\crosshid-nsh.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\CrossHid NSH"
  CreateShortCut "$SMPROGRAMS\CrossHid NSH\CrossHid NSH.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icons\icon.ico" 0

  WriteRegStr HKCU "Software\CrossHidNSH" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\CrossHidNSH" "Version" "${APP_VERSION}"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "Publisher" "CrossHid"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\icons\icon.ico"
  WriteRegStr HKCU "${APP_UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${APP_UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${APP_UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\CrossHid NSH\CrossHid NSH.lnk"
  RMDir "$SMPROGRAMS\CrossHid NSH"
  DeleteRegKey HKCU "Software\CrossHidNSH"
  DeleteRegKey HKCU "${APP_UNINSTALL_KEY}"
  RMDir /r "$INSTDIR"
SectionEnd
