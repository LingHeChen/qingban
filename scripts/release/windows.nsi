Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
Name "轻办"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\QingbanDesktop"
BrandingText "轻办  ${VERSION}    ·    Windows x64"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=2052 "ProductName" "轻办"
VIAddVersionKey /LANG=2052 "FileDescription" "轻办安装程序"
VIAddVersionKey /LANG=2052 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "LegalCopyright" "轻办"

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\QingbanDesktop"

!define CAPABILITIES "Software\QingbanDesktop\Capabilities"
!define REGISTERED "Software\RegisteredApplications"

; Advertise candidates without changing any existing extension default.
!macro QingbanTypes OP
    !insertmacro ${OP} docx "文字文档"
    !insertmacro ${OP} doc "旧版文字文档"
    !insertmacro ${OP} xlsx "电子表格"
    !insertmacro ${OP} xls "旧版电子表格"
    !insertmacro ${OP} csv "CSV 表格"
    !insertmacro ${OP} pptx "演示文稿"
    !insertmacro ${OP} ppt "旧版演示文稿"
    !insertmacro ${OP} pdf "PDF 文档"
    !insertmacro ${OP} md "Markdown 文档"
!macroend

!macro RegisterType EXT TITLE
    WriteRegStr HKCU "${CAPABILITIES}\FileAssociations" ".${EXT}" "QingbanDesktop.${EXT}"
    WriteRegStr HKCU "Software\Classes\QingbanDesktop.${EXT}" "" "轻办 ${TITLE}"
    WriteRegStr HKCU "Software\Classes\QingbanDesktop.${EXT}\DefaultIcon" "" '"$INSTDIR\Qingban.exe",0'
    WriteRegStr HKCU "Software\Classes\QingbanDesktop.${EXT}\shell\open\command" "" '"$INSTDIR\Qingban.exe" "%1"'
    WriteRegStr HKCU "Software\Classes\.${EXT}\OpenWithProgids" "QingbanDesktop.${EXT}" ""
!macroend

!macro UnregisterType EXT TITLE
    DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "QingbanDesktop.${EXT}"
    DeleteRegKey /ifempty HKCU "Software\Classes\.${EXT}\OpenWithProgids"
    DeleteRegKey HKCU "Software\Classes\QingbanDesktop.${EXT}"
!macroend

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEPAGE_TITLE "安装轻办 ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "轻办可在本机打开和编辑 DOCX、XLSX、PPTX、PDF、Markdown 与 CSV。$\r$\n$\r$\n将为当前用户安装到$\r$\n$INSTDIR$\r$\n$\r$\n安装后可从开始菜单打开轻办。安装程序会保留现有默认应用。$\r$\n$\r$\n如果轻办正在运行，请先保存文件并退出。"
!define MUI_FINISHPAGE_TITLE "轻办已安装"
!define MUI_FINISHPAGE_TEXT "现在可以从开始菜单打开轻办。"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
    ${IfNot} ${RunningX64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_ICONSTOP|MB_OK "请使用 Windows 10 或 11 的 64 位系统。" /SD IDOK
        Abort
    ${EndIf}
FunctionEnd

; Windows can keep the running image locked. Check before touching the
; existing installation so a cancelled update/uninstall leaves it intact.
!macro CheckWritableApp
    IfFileExists "$INSTDIR\Qingban.exe" check finished
check:
    ClearErrors
    FileOpen $0 "$INSTDIR\Qingban.exe" a
    IfErrors busy
    FileClose $0
    Goto finished
busy:
    MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "无法更新程序文件。请保存文档、退出轻办并确认安装目录可写，再点击“重试”。" /SD IDCANCEL IDRETRY check
    Abort
finished:
!macroend

Section "轻办"
    !insertmacro CheckWritableApp
    SetRegView 64
    SetShellVarContext current
    !include "${FILES_NSH}"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\轻办"
    CreateShortcut "$SMPROGRAMS\轻办\轻办.lnk" "$INSTDIR\Qingban.exe"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "轻办"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\Qingban.exe"
    WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
    WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" ${SIZE_KB}

    WriteRegStr HKCU "${CAPABILITIES}" "ApplicationName" "轻办"
    WriteRegStr HKCU "${CAPABILITIES}" "ApplicationDescription" "打开和编辑文字文档、表格、演示文稿、PDF 和 Markdown"
    WriteRegStr HKCU "${CAPABILITIES}" "ApplicationIcon" '"$INSTDIR\Qingban.exe",0'
    !insertmacro QingbanTypes RegisterType
    WriteRegStr HKCU "${REGISTERED}" "轻办" "${CAPABILITIES}"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Uninstall"
    !insertmacro CheckWritableApp
    SetRegView 64
    SetShellVarContext current
    ; Delete only the packaged files. Preserve user documents and preferences.
    !include "${DELETE_NSH}"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"

    ; A previous uninstaller must leave a newer installation alone.
    ReadRegStr $0 HKCU "${UNINST_KEY}" "InstallLocation"
    ${If} $0 == "$INSTDIR"
        Delete "$SMPROGRAMS\轻办\轻办.lnk"
        RMDir "$SMPROGRAMS\轻办"
        ReadRegStr $1 HKCU "${REGISTERED}" "轻办"
        ${If} $1 == "${CAPABILITIES}"
            DeleteRegValue HKCU "${REGISTERED}" "轻办"
        ${EndIf}
        !insertmacro QingbanTypes UnregisterType
        DeleteRegKey HKCU "${CAPABILITIES}"
        DeleteRegKey /ifempty HKCU "Software\QingbanDesktop"
        DeleteRegKey HKCU "${UNINST_KEY}"
        System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
    ${EndIf}
SectionEnd
