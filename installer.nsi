!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

; Ensure installed Lumien binary is closed gracefully before modifying files (LUM-003 / R2-06).
; Passes $INSTDIR via process-local env var so spaces/parentheses never split PowerShell arguments.
!macro RequireInstalledLumienClosed
    System::Call 'kernel32::SetEnvironmentVariableW(w "LUMIEN_CHECK_DIR", w "$INSTDIR") i.r0'
    ${If} $0 == 0
        Abort "Could not configure directory check for $INSTDIR."
    ${EndIf}
    ${Do}
        nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "$$dir = $$env:LUMIEN_CHECK_DIR; if ([string]::IsNullOrWhiteSpace($$dir)) { exit 2 }; foreach ($$n in 'lumien.exe','lumien-app.exe') { $$p = Join-Path $$dir $$n; if (Test-Path -LiteralPath $$p) { try { $$s = [IO.File]::Open($$p, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None); $$s.Close() } catch { exit 1 } } }; exit 0"`
        Pop $0
        ${If} $0 == 0
            ${ExitDo}
        ${EndIf}
        ${If} $0 != 1
            System::Call 'kernel32::SetEnvironmentVariableW(w "LUMIEN_CHECK_DIR", i 0)'
            Abort "Could not verify whether Lumien is running in $INSTDIR (exit $0)."
        ${EndIf}
        IfSilent +2 0
            MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Lumien is currently running from $INSTDIR.$\r$\n$\r$\nPlease quit Lumien from the system tray so unsaved layout changes can be saved, then click Retry." IDRETRY +2
        System::Call 'kernel32::SetEnvironmentVariableW(w "LUMIEN_CHECK_DIR", i 0)'
        Abort "Lumien is still running in $INSTDIR. Quit it from the system tray and retry."
    ${Loop}
    System::Call 'kernel32::SetEnvironmentVariableW(w "LUMIEN_CHECK_DIR", i 0)'
!macroend

SetCompressor /SOLID lzma

; Version comes from Cargo.toml via build-installer.ps1 (makensis /DVERSION=x.y.z)
!ifndef VERSION
  !error "Pass /DVERSION=x.y.z (see scripts/build-installer.ps1)"
!endif

; General
Name "Lumien"
!system 'cmd.exe /c if not exist "releases\download" mkdir "releases\download"'
OutFile "releases\download\lumien_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Lumien"
InstallDirRegKey HKCU "Software\Alexis\Lumien" "InstallLocation"
RequestExecutionLevel user
Unicode true

; Version Info
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Lumien"
VIAddVersionKey "CompanyName" "Alexis"
VIAddVersionKey "LegalCopyright" "Alexis"
VIAddVersionKey "FileDescription" "Lumien Installer"
VIAddVersionKey "FileVersion" "${VERSION}.0"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Interface Settings
!define MUI_ABORTWARNING
!define MUI_ICON "crates\lumien\assets\icon.ico"
!define MUI_UNICON "crates\lumien\assets\icon.ico"

; Pages
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES

; Finish page with option to run
!define MUI_FINISHPAGE_RUN "$INSTDIR\lumien.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch Lumien"
!insertmacro MUI_PAGE_FINISH

; Uninstaller Pages
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; Languages
!insertmacro MUI_LANGUAGE "English"

; Installer Section
Section "Lumien" SecLumien
    DetailPrint "Checking whether installed Lumien is closed..."
    !insertmacro RequireInstalledLumienClosed

    SetOutPath "$INSTDIR"
    Delete "$INSTDIR\lumien-app.exe"
    File "target\release\lumien.exe"
    File /nonfatal "target\release\lumien-cli.exe"
    File "README.md"
    File /oname=icon.ico "crates\lumien\assets\icon.ico"

    ; Store installation folder
    WriteRegStr HKCU "Software\Alexis\Lumien" "InstallLocation" "$INSTDIR"

    ; Create uninstaller
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Create Start Menu shortcut
    CreateDirectory "$SMPROGRAMS\Lumien"
    CreateShortcut "$SMPROGRAMS\Lumien\Lumien.lnk" "$INSTDIR\lumien.exe" "" "$INSTDIR\icon.ico" 0
    CreateShortcut "$SMPROGRAMS\Lumien\Uninstall.lnk" "$INSTDIR\uninstall.exe"

    ; Create Desktop shortcut
    CreateShortcut "$DESKTOP\Lumien.lnk" "$INSTDIR\lumien.exe" "" "$INSTDIR\icon.ico" 0

    ; Write Add/Remove Programs registry entries
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Lumien" '"$INSTDIR\lumien.exe" --autostart'
    ; Migrate legacy elevated autostart task (lumien-app.exe / lumien-desktop.exe -> lumien.exe)
    nsExec::Exec 'cmd.exe /C schtasks /Query /TN "Lumien" /XML | findstr /I "lumien-app.exe lumien-desktop.exe"'
    Pop $0
    StrCmp $0 0 0 +3
    DetailPrint "Migrating elevated autostart task to lumien.exe..."
    ExecShellWait "runas" "$INSTDIR\lumien.exe" "--register-autostart" SW_HIDE
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "DisplayName" "Lumien"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "Publisher" "Alexis"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "DisplayIcon" "$INSTDIR\icon.ico"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "HelpLink" "https://github.com/alexeikmun/lumien"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "URLInfoAbout" "https://github.com/alexeikmun/lumien"
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "NoRepair" 1

    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    IntFmt $0 "0x%08X" $0
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien" "EstimatedSize" "$0"
SectionEnd

; Uninstaller Section
Section "Uninstall"
    DetailPrint "Checking whether installed Lumien is closed..."
    !insertmacro RequireInstalledLumienClosed

    ; Remove files
    Delete "$INSTDIR\lumien.exe"
    Delete "$INSTDIR\lumien-app.exe"
    Delete "$INSTDIR\lumien-cli.exe"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\icon.ico"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"

    ; Remove shortcuts
    Delete "$SMPROGRAMS\Lumien\Lumien.lnk"
    Delete "$SMPROGRAMS\Lumien\Uninstall.lnk"
    RMDir "$SMPROGRAMS\Lumien"
    Delete "$DESKTOP\Lumien.lnk"

    ; Remove registry entries
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumien"
    DeleteRegKey HKCU "Software\Alexis\Lumien"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Lumien"
SectionEnd
