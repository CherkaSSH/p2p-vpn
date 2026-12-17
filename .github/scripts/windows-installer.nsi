Unicode true
RequestExecutionLevel admin
!include MUI2.nsh
!include x64.nsh

Name "p2p-vpn"
OutFile "${OUTPUT}"
SetCompressor /FINAL lzma
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\p2p-vpn"
!define MUI_ICON "${PAYLOAD}/p2p-vpn.ico"
!define MUI_UNICON "${PAYLOAD}/p2p-vpn.ico"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "p2p-vpn"
VIAddVersionKey FileDescription "p2p-vpn Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "p2p-vpn contributors"

!define MUI_WELCOMEPAGE_TEXT "$(Welcome)"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "$(NextSteps)"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

LangString Welcome ${LANG_ENGLISH} "Install p2p-vpn ${VERSION} and Wintun for all users. Setup selects the right version for your PC.$\r$\n$\r$\nBefore updating, disconnect the VPN and quit p2p-vpn from the system tray. Your profiles will be kept."
LangString Welcome ${LANG_RUSSIAN} "Установщик подберёт версию p2p-vpn ${VERSION} и Wintun для вашего компьютера. Приложение будет доступно всем пользователям.$\r$\n$\r$\nПеред обновлением отключите VPN и закройте p2p-vpn через значок в трее. Профили сохранятся."
LangString NextSteps ${LANG_ENGLISH} "Open p2p-vpn on your desktop and create or join a network.$\r$\n$\r$\nTo start the VPN, open p2p-vpn Connect from Start and approve the administrator prompt. Keep the console open while connected. Press Ctrl+C there to disconnect."
LangString NextSteps ${LANG_RUSSIAN} "Откройте p2p-vpn на рабочем столе. Создайте сеть или присоединитесь по приглашению.$\r$\n$\r$\nЗапустите p2p-vpn Connect из меню «Пуск» и подтвердите запрос прав администратора. Оставьте окно консоли открытым. Чтобы отключиться, нажмите в нём Ctrl+C."
LangString Busy ${LANG_ENGLISH} "Disconnect the VPN and quit p2p-vpn from the system tray, then retry."
LangString Busy ${LANG_RUSSIAN} "Отключите VPN, закройте p2p-vpn через значок в трее и повторите попытку."
LangString ShortcutError ${LANG_ENGLISH} "Could not create the Start menu shortcuts."
LangString ShortcutError ${LANG_RUSSIAN} "Не удалось создать ярлыки в меню «Пуск»."

; Never replace a running installation or remove its uninstall entry.
!macro CheckClosed
  IfFileExists "$INSTDIR\p2p-vpn.exe" 0 ready
  retry:
    ClearErrors
    FileOpen $0 "$INSTDIR\p2p-vpn.exe" a
    IfErrors busy
    FileClose $0
    Goto ready
  busy:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Busy)" /SD IDCANCEL IDRETRY retry
    Abort
  ready:
!macroend

!macro InstallArch arch
  File "${PAYLOAD}/${arch}/p2p-vpn.exe"
  File "${PAYLOAD}/${arch}/wintun.dll"
!macroend

Section
  SetShellVarContext all
  ${If} ${IsNativeIA32}
    StrCpy $INSTDIR "$PROGRAMFILES32\p2p-vpn"
  ${Else}
    SetRegView 64
    StrCpy $INSTDIR "$PROGRAMFILES64\p2p-vpn"
  ${EndIf}
  !insertmacro CheckClosed
  SetOutPath "$INSTDIR"
  ${If} ${IsNativeAMD64}
    !insertmacro InstallArch x86_64
  ${ElseIf} ${IsNativeARM64}
    !insertmacro InstallArch aarch64
  ${ElseIf} ${IsNativeIA32}
    !insertmacro InstallArch i686
  ${Else}
    Abort "Unsupported CPU"
  ${EndIf}
  File "${PAYLOAD}/x86_64/Wintun-LICENSE.txt"
  File "${PAYLOAD}/p2p-vpn.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" DisplayName "p2p-vpn"
  WriteRegStr HKLM "${UNINSTALL_KEY}" DisplayVersion "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" DisplayIcon "$INSTDIR\p2p-vpn.ico"
  WriteRegStr HKLM "${UNINSTALL_KEY}" InstallLocation "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" UninstallString '$\"$INSTDIR\Uninstall.exe$\"'
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" NoModify 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" NoRepair 1

  CreateShortcut "$DESKTOP\p2p-vpn.lnk" "$INSTDIR\p2p-vpn.exe" "ui" "$INSTDIR\p2p-vpn.ico" 0 SW_SHOWMINIMIZED
  CreateShortcut "$SMPROGRAMS\p2p-vpn.lnk" "$INSTDIR\p2p-vpn.exe" "ui" "$INSTDIR\p2p-vpn.ico" 0 SW_SHOWMINIMIZED

  ; Only the tunnel needs the administrator prompt for Wintun.
  CreateShortcut "$SMPROGRAMS\p2p-vpn Connect.lnk" "$INSTDIR\p2p-vpn.exe" "up" "$INSTDIR\p2p-vpn.ico"
  IfErrors failed
  ; MS-SHLLINK 2.1.1: RunAsUser is bit 13 of LinkFlags at offset 0x14.
  FileOpen $0 "$SMPROGRAMS\p2p-vpn Connect.lnk" a
  IfErrors failed
  FileSeek $0 0x15 SET
  FileReadByte $0 $1
  IntOp $1 $1 | 0x20
  FileSeek $0 0x15 SET
  FileWriteByte $0 $1
  FileClose $0
  IfErrors failed done
  failed:
    Abort "$(ShortcutError)"
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  ${IfNot} ${IsNativeIA32}
    SetRegView 64
  ${EndIf}
  !insertmacro CheckClosed
  Delete "$DESKTOP\p2p-vpn.lnk"
  Delete "$SMPROGRAMS\p2p-vpn.lnk"
  Delete "$SMPROGRAMS\p2p-vpn Connect.lnk"
  Delete "$INSTDIR\p2p-vpn.exe"
  Delete "$INSTDIR\wintun.dll"
  Delete "$INSTDIR\Wintun-LICENSE.txt"
  Delete "$INSTDIR\p2p-vpn.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UNINSTALL_KEY}"

  ; Do not remove associations belonging to a portable copy.
  ReadRegStr $0 HKCU "Software\Classes\dpvn\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\p2p-vpn.exe" ui "%1"'
    DeleteRegKey HKCU "Software\Classes\dpvn"
  ${EndIf}
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "p2p-vpn"
  ${If} $0 == '"$INSTDIR\p2p-vpn.exe" ui --minimized'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "p2p-vpn"
  ${EndIf}
SectionEnd
