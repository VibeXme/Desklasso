; Desklasso NSIS Installer
; Builds a single Desklasso-Setup.exe: a per-user install (no UAC) that installs the
; WebView2 Runtime only if it is missing, then unpacks the app.
; Run from build_vmax_release.ps1, or pass /DPRODUCT_VERSION=x.y.z.
!ifndef PRODUCT_VERSION
  !define PRODUCT_VERSION "0.0.0"
!endif

; The name people see. INSTALL_NAME is the old name: the registry keys keep it, so this installer
; finds and upgrades what older versions installed, in the folder they are in.
!define PRODUCT_NAME "Desklasso"
!define PRODUCT_PUBLISHER "Desklasso"
!define INSTALL_NAME "VmaX"
!define PRODUCT_WEB_SITE "https://vibexme.github.io/Desklasso/"
!define APP_EXE "Desklasso.exe"
!define OLD_EXE "VmaX.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${INSTALL_NAME}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

Unicode true
Name "${PRODUCT_NAME} ${PRODUCT_VERSION}"
OutFile "Desklasso-Setup.exe"
InstallDir "$LOCALAPPDATA\${PRODUCT_NAME}"
InstallDirRegKey HKCU "Software\${INSTALL_NAME}" "InstallDir"
RequestExecutionLevel user
ShowInstDetails show

; Modern UI pages
!define MUI_ABORTWARNING
!define MUI_ICON "${NSISDIR}\Contrib\Graphics\Icons\modern-install.ico"
!define MUI_UNICON "${NSISDIR}\Contrib\Graphics\Icons\modern-uninstall.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${NSISDIR}\Contrib\Graphics\Wizard\win.bmp"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!define MUI_FINISHPAGE_RUN_TEXT "Launch Desklasso"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "English"

; Embedded prerequisite, downloaded to this folder by build_vmax_release.ps1
!define WEBVIEW2_BOOTSTRAPPER "MicrosoftEdgeWebview2Setup.exe"

Section "Desklasso" SEC_MAIN
    SectionIn RO
    SetShellVarContext current
    ; --- 1. Install WebView2 Runtime if it is missing (per-user, silent) ---
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ReadRegStr $1 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ReadRegStr $2 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 == ""
    ${AndIf} $1 == ""
    ${AndIf} $2 == ""
        InitPluginsDir
        SetOutPath "$PLUGINSDIR"
        File "${WEBVIEW2_BOOTSTRAPPER}"
        DetailPrint "Installing Microsoft Edge WebView2 Runtime..."
        nsExec::ExecToLog '"$PLUGINSDIR\${WEBVIEW2_BOOTSTRAPPER}" /silent /install'
        Pop $0
        ${If} $0 != "0"
            MessageBox MB_ICONEXCLAMATION "WebView2 Runtime setup returned code $0. If Desklasso does not open, install the Microsoft Edge WebView2 Runtime and run this installer again."
        ${EndIf}
    ${EndIf}

    ; --- 2. Close a running Desklasso so its files can be replaced ---
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /IM "${APP_EXE}" /F /T'
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /IM "${OLD_EXE}" /F /T'
    Sleep 800

    ; --- 3. Copy application files ---
    SetOutPath "$INSTDIR"
    File /r "app\*"
    Delete "$INSTDIR\VmaXService.exe"
    ; Pinned icons still lead to the old file, which only opens the new one.
    ${If} ${FileExists} "$INSTDIR\${OLD_EXE}"
        CopyFiles /SILENT "$INSTDIR\${APP_EXE}" "$INSTDIR\${OLD_EXE}"
    ${EndIf}

    ; --- 4. Create uninstaller ---
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    ; --- 5. Per-user registry for detection, upgrades and Apps & features ---
    WriteRegStr HKCU "Software\${INSTALL_NAME}" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "Software\${INSTALL_NAME}" "Version" "${PRODUCT_VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT_NAME}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PRODUCT_PUBLISHER}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${PRODUCT_WEB_SITE}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

    ; --- 6. Start Menu shortcuts ---
    ; 7.10.0 was called Rigloop.
    RMDir /r "$SMPROGRAMS\${INSTALL_NAME}"
    RMDir /r "$SMPROGRAMS\Rigloop"
    CreateDirectory "$SMPROGRAMS\${PRODUCT_NAME}"
    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\${PRODUCT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\Uninstall Desklasso.lnk" "$INSTDIR\Uninstall.exe"
    ${If} ${FileExists} "$DESKTOP\${INSTALL_NAME}.lnk"
    ${OrIf} ${FileExists} "$DESKTOP\Rigloop.lnk"
        Delete "$DESKTOP\${INSTALL_NAME}.lnk"
        Delete "$DESKTOP\Rigloop.lnk"
        CreateShortCut "$DESKTOP\${PRODUCT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    ${EndIf}
SectionEnd

Section /o "Desktop shortcut" SEC_DESKTOP
    CreateShortCut "$DESKTOP\${PRODUCT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

Section /o "UAC & lock-screen control (service)" SEC_UAC_SERVICE
    DetailPrint "Installing Desklasso Secure Desktop Service (administrator approval required)..."
    ExecShellWait "runas" "$INSTDIR\DesklassoService.exe" "--install" SW_HIDE
SectionEnd

Function .onInit
    ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\DesklassoService" "ImagePath"
    ${If} $0 == ""
        ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\VmaXService" "ImagePath"
    ${EndIf}
    ${If} $0 != ""
        SectionGetFlags ${SEC_UAC_SERVICE} $1
        IntOp $1 $1 | ${SF_SELECTED}
        SectionSetFlags ${SEC_UAC_SERVICE} $1
    ${EndIf}
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_MAIN} "Desklasso itself (plus its service helper) and Microsoft Edge WebView2 Runtime if missing."
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} "Put a Desklasso shortcut on your desktop."
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_UAC_SERVICE} "Opt-in Windows service (needs Admin UAC) so Desklasso can see and click UAC prompts and the lock screen. Warning: anyone you let control your PC, including a friend with Skip approval, can click Yes on admin prompts."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
    SetShellVarContext current
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /IM "${APP_EXE}" /F /T'
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /IM "${OLD_EXE}" /F /T'
    Sleep 500
    ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\DesklassoService" "ImagePath"
    ${If} $0 == ""
        ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\VmaXService" "ImagePath"
    ${EndIf}
    ${If} $0 != ""
        ExecShellWait "runas" "$INSTDIR\DesklassoService.exe" "--uninstall" SW_HIDE
    ${EndIf}
    RMDir /r "$SMPROGRAMS\${PRODUCT_NAME}"
    Delete "$DESKTOP\${PRODUCT_NAME}.lnk"
    RMDir /r "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    DeleteRegKey HKCU "Software\${INSTALL_NAME}"
SectionEnd
