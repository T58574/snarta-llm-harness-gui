!ifndef VERSION
  !define VERSION "0.1.0"
!endif

!define APP_NAME "Snarta"
!define APP_EXE "snarta.exe"
!define APP_PUBLISHER "Snarta"
!define APP_URL "https://github.com/T58574/snarta-llm-harness-gui"

!include "MUI2.nsh"

Name "${APP_NAME} ${VERSION}"
OutFile "..\dist-release\Snarta_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Snarta"
InstallDirRegKey HKCU "Software\Snarta" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Unicode True

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

Section "Snarta" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"

  File "..\target\release\${APP_EXE}"
  File "..\README.md"
  File "..\README.ru.md"

  CreateDirectory "$INSTDIR\models"
  CreateDirectory "$INSTDIR\runtime"
  CreateDirectory "$INSTDIR\life"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\Snarta"
  CreateShortCut "$SMPROGRAMS\Snarta\Snarta.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\Snarta\Uninstall Snarta.lnk" "$INSTDIR\uninstall.exe"
  CreateShortCut "$DESKTOP\Snarta.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0

  WriteRegStr HKCU "Software\Snarta" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\Snarta.lnk"
  Delete "$SMPROGRAMS\Snarta\Snarta.lnk"
  Delete "$SMPROGRAMS\Snarta\Uninstall Snarta.lnk"
  RMDir "$SMPROGRAMS\Snarta"

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README.ru.md"
  Delete "$INSTDIR\uninstall.exe"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Snarta"
  DeleteRegKey HKCU "Software\Snarta"
SectionEnd
