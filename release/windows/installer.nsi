; Native current-user installation. Updater invocations use /S and /D=<installation directory>.
Unicode true
RequestExecutionLevel user
; DPI-aware, so Windows does not stretch the installer on scaled displays and blur its text. NSIS
; keeps the checkboxes on the components page at 16 pixels.
ManifestDPIAware true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "Sections.nsh"
!include "FileFunc.nsh"
!define INLAY_INSTALL_KEY "Software\Inlay\NSIS"
!define INLAY_APP_PATH_KEY "Software\Microsoft\Windows\CurrentVersion\App Paths\inlay.exe"

Name "Inlay"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\inlay"
; App Paths is already present in earlier Inlay installs. NSIS strips the executable name.
InstallDirRegKey HKCU "${INLAY_APP_PATH_KEY}" ""
Icon "${SOURCE}\inlay.ico"
UninstallIcon "${SOURCE}\inlay.ico"
VIProductVersion "${VIVERSION}"
VIAddVersionKey /LANG=1033 "ProductName" "Inlay"
VIAddVersionKey /LANG=1033 "FileDescription" "Inlay installer"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "CompanyName" "Inlay"
VIAddVersionKey /LANG=1033 "LegalCopyright" "See Inlay for copyright notices."
!ifdef SIGN_SCRIPT
  !uninstfinalize 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "${SIGN_SCRIPT}" -FilePath "%1"' = 0
!endif
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\inlay.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

; The optional section that lists inlay under the supported file types.
LangString FileTypesSection ${LANG_ENGLISH} "Associate file types"
LangString FileTypesSection ${LANG_SIMPCHINESE} "关联文件类型"
LangString FileTypesText ${LANG_ENGLISH} "Lists Inlay among the programs for source and text files. A type opened with Inlay by default then shows its own document icon. Windows may ask once which program to use for these files."
LangString FileTypesText ${LANG_SIMPCHINESE} "把 Inlay 列为源代码和文本文件的可选程序。设为默认程序的类型会显示各自的文档图标。Windows 可能会询问一次用哪个程序打开这些文件。"

; The optional section that adds inlay to the Explorer context menu.
LangString ContextMenuSection ${LANG_ENGLISH} "Explorer context menu"
LangString ContextMenuSection ${LANG_SIMPCHINESE} "资源管理器右键菜单"
LangString ContextMenuText ${LANG_ENGLISH} "Adds Open with Inlay to the context menu of files and Open in Inlay to that of folders. It can be turned off later in Inlay's settings."
LangString ContextMenuText ${LANG_SIMPCHINESE} "在文件的右键菜单中加入“通过 Inlay 打开”，在文件夹的右键菜单中加入“在 Inlay 中打开”。之后可以在 Inlay 的设置中关闭。"

; Explorer context menu labels, in the installer's language.
LangString OpenFileVerb ${LANG_ENGLISH} "Open with Inlay"
LangString OpenFileVerb ${LANG_SIMPCHINESE} "通过 Inlay 打开"
LangString OpenFolderVerb ${LANG_ENGLISH} "Open in Inlay"
LangString OpenFolderVerb ${LANG_SIMPCHINESE} "在 Inlay 中打开"

; Asked while Inlay runs from the installation folder (see WaitForInlay).
LangString InlayRunning ${LANG_ENGLISH} "Inlay is running. Close all Inlay windows and try again."
LangString InlayRunning ${LANG_SIMPCHINESE} "Inlay 正在运行。请关闭所有 Inlay 窗口后重试。"

; Types inlay can open, listed under Applications\inlay.exe\SupportedTypes: inlay appears in
; "Open with" > "Choose another app" for them. Nothing is written under the types themselves unless
; the optional file types section is selected, so Windows keeps their default program and icon and
; does not ask which program to use; scripts still run on double-click. Keep this list
; sorted alphabetically and verified by xtask::file_types tests.
; Registry keys ignore case; upper case gives the "JSON File" name the shell shows for a type.
; The second argument names the type's document icon in the icons folder (release/windows/icons).
!macro ForEachFileType Action
  !insertmacro ${Action} ASD code
  !insertmacro ${Action} ASH script
  !insertmacro ${Action} ASTRO markup
  !insertmacro ${Action} ATOM markup
  !insertmacro ${Action} AXAML markup
  !insertmacro ${Action} BASH script
  !insertmacro ${Action} BB code
  !insertmacro ${Action} BZL python
  !insertmacro ${Action} C c
  !insertmacro ${Action} CC c
  !insertmacro ${Action} CFG config
  !insertmacro ${Action} CJ code
  !insertmacro ${Action} CJS javascript
  !insertmacro ${Action} CL code
  !insertmacro ${Action} CLJ code
  !insertmacro ${Action} CLJC code
  !insertmacro ${Action} CLJS code
  !insertmacro ${Action} CLS markup
  !insertmacro ${Action} CMAKE code
  !insertmacro ${Action} CODE-WORKSPACE project
  !insertmacro ${Action} CONF config
  !insertmacro ${Action} CPP c
  !insertmacro ${Action} CPPM c
  !insertmacro ${Action} CS code
  !insertmacro ${Action} CSPROJ markup
  !insertmacro ${Action} CSS style
  !insertmacro ${Action} CSV table
  !insertmacro ${Action} CSX code
  !insertmacro ${Action} CTS typescript
  !insertmacro ${Action} CU c
  !insertmacro ${Action} CUH c
  !insertmacro ${Action} CXX c
  !insertmacro ${Action} DART code
  !insertmacro ${Action} DESKTOP config
  !insertmacro ${Action} DIFF text
  !insertmacro ${Action} DOCKERFILE config
  !insertmacro ${Action} DTS code
  !insertmacro ${Action} DTSI code
  !insertmacro ${Action} DTX markup
  !insertmacro ${Action} EDN code
  !insertmacro ${Action} ENV config
  !insertmacro ${Action} EPUB text
  !insertmacro ${Action} ERL code
  !insertmacro ${Action} ESCRIPT code
  !insertmacro ${Action} ETS code
  !insertmacro ${Action} EX code
  !insertmacro ${Action} EXS code
  !insertmacro ${Action} FISH script
  !insertmacro ${Action} FS code
  !insertmacro ${Action} FSI code
  !insertmacro ${Action} FSPROJ markup
  !insertmacro ${Action} FSX code
  !insertmacro ${Action} GD code
  !insertmacro ${Action} GEMSPEC code
  !insertmacro ${Action} GEOJSON json
  !insertmacro ${Action} GO go
  !insertmacro ${Action} GODOT config
  !insertmacro ${Action} GQL code
  !insertmacro ${Action} GRADLE code
  !insertmacro ${Action} GRAPHQL code
  !insertmacro ${Action} GRAPHQLS code
  !insertmacro ${Action} GROOVY code
  !insertmacro ${Action} H c
  !insertmacro ${Action} HCL code
  !insertmacro ${Action} HH c
  !insertmacro ${Action} HPP c
  !insertmacro ${Action} HRL code
  !insertmacro ${Action} HS code
  !insertmacro ${Action} HSC code
  !insertmacro ${Action} HTM markup
  !insertmacro ${Action} HTML markup
  !insertmacro ${Action} HTTP code
  !insertmacro ${Action} HXX c
  !insertmacro ${Action} INF config
  !insertmacro ${Action} INI config
  !insertmacro ${Action} INL c
  !insertmacro ${Action} INLAY-PROJECT project
  !insertmacro ${Action} INO c
  !insertmacro ${Action} IPP c
  !insertmacro ${Action} IPR project
  !insertmacro ${Action} IPYNB json
  !insertmacro ${Action} IXX c
  !insertmacro ${Action} JAI code
  !insertmacro ${Action} JAVA code
  !insertmacro ${Action} JBUILDER code
  !insertmacro ${Action} JL code
  !insertmacro ${Action} JS javascript
  !insertmacro ${Action} JSON json
  !insertmacro ${Action} JSON5 json
  !insertmacro ${Action} JSONC json
  !insertmacro ${Action} JSONL json
  !insertmacro ${Action} JSX javascript
  !insertmacro ${Action} KML markup
  !insertmacro ${Action} KSH script
  !insertmacro ${Action} KT code
  !insertmacro ${Action} KTS code
  !insertmacro ${Action} LESS style
  !insertmacro ${Action} LIQUID markup
  !insertmacro ${Action} LISP code
  !insertmacro ${Action} LOG text
  !insertmacro ${Action} LSP code
  !insertmacro ${Action} LTX markup
  !insertmacro ${Action} LUA code
  !insertmacro ${Action} LUAU code
  !insertmacro ${Action} M code
  !insertmacro ${Action} MAK script
  !insertmacro ${Action} MARKDOWN markdown
  !insertmacro ${Action} MD markdown
  !insertmacro ${Action} MDOWN markdown
  !insertmacro ${Action} MERMAID code
  !insertmacro ${Action} MJS javascript
  !insertmacro ${Action} MK script
  !insertmacro ${Action} MKD markdown
  !insertmacro ${Action} MKDN markdown
  !insertmacro ${Action} ML code
  !insertmacro ${Action} MLI code
  !insertmacro ${Action} MLL code
  !insertmacro ${Action} MLY code
  !insertmacro ${Action} MM code
  !insertmacro ${Action} MMD code
  !insertmacro ${Action} MTS typescript
  !insertmacro ${Action} NDJSON json
  !insertmacro ${Action} NIX code
  !insertmacro ${Action} NJK markup
  !insertmacro ${Action} NOMAD code
  !insertmacro ${Action} NU script
  !insertmacro ${Action} NUNJUCKS markup
  !insertmacro ${Action} NUSPEC markup
  !insertmacro ${Action} PATCH text
  !insertmacro ${Action} PDF text
  !insertmacro ${Action} PHP code
  !insertmacro ${Action} PHP3 code
  !insertmacro ${Action} PHP4 code
  !insertmacro ${Action} PHP5 code
  !insertmacro ${Action} PHP8 code
  !insertmacro ${Action} PHPS code
  !insertmacro ${Action} PHTML code
  !insertmacro ${Action} PL code
  !insertmacro ${Action} PLIST markup
  !insertmacro ${Action} PM code
  !insertmacro ${Action} POD code
  !insertmacro ${Action} PODSPEC code
  !insertmacro ${Action} PROPERTIES config
  !insertmacro ${Action} PROPS markup
  !insertmacro ${Action} PROTO code
  !insertmacro ${Action} PS1 script
  !insertmacro ${Action} PSD1 script
  !insertmacro ${Action} PSGI code
  !insertmacro ${Action} PSM1 script
  !insertmacro ${Action} PY python
  !insertmacro ${Action} PYI python
  !insertmacro ${Action} R code
  !insertmacro ${Action} RAKE code
  !insertmacro ${Action} RB code
  !insertmacro ${Action} RBI code
  !insertmacro ${Action} REST code
  !insertmacro ${Action} RESX markup
  !insertmacro ${Action} ROCKSPEC code
  !insertmacro ${Action} RPROFILE code
  !insertmacro ${Action} RS rust
  !insertmacro ${Action} RSS markup
  !insertmacro ${Action} SASS style
  !insertmacro ${Action} SC code
  !insertmacro ${Action} SCALA code
  !insertmacro ${Action} SCSS style
  !insertmacro ${Action} SERVICE config
  !insertmacro ${Action} SH script
  !insertmacro ${Action} SQL code
  !insertmacro ${Action} STAR python
  !insertmacro ${Action} STORYBOARD markup
  !insertmacro ${Action} STY markup
  !insertmacro ${Action} SUBLIME-PROJECT project
  !insertmacro ${Action} SV code
  !insertmacro ${Action} SVELTE markup
  !insertmacro ${Action} SVG markup
  !insertmacro ${Action} SVH code
  !insertmacro ${Action} SWIFT code
  !insertmacro ${Action} T code
  !insertmacro ${Action} TAB table
  !insertmacro ${Action} TARGETS markup
  !insertmacro ${Action} TEX markup
  !insertmacro ${Action} TF code
  !insertmacro ${Action} TFTEST code
  !insertmacro ${Action} TFVARS code
  !insertmacro ${Action} TOML config
  !insertmacro ${Action} TPP c
  !insertmacro ${Action} TRES config
  !insertmacro ${Action} TS typescript
  !insertmacro ${Action} TSCN config
  !insertmacro ${Action} TSV table
  !insertmacro ${Action} TSX typescript
  !insertmacro ${Action} TXT text
  !insertmacro ${Action} TYP code
  !insertmacro ${Action} V code
  !insertmacro ${Action} VBPROJ markup
  !insertmacro ${Action} VCXPROJ markup
  !insertmacro ${Action} VH code
  !insertmacro ${Action} VUE markup
  !insertmacro ${Action} WEBMANIFEST json
  !insertmacro ${Action} WSDL markup
  !insertmacro ${Action} WXML markup
  !insertmacro ${Action} WXS code
  !insertmacro ${Action} WXSS style
  !insertmacro ${Action} XAML markup
  !insertmacro ${Action} XCSCHEME markup
  !insertmacro ${Action} XHTML markup
  !insertmacro ${Action} XIB markup
  !insertmacro ${Action} XML markup
  !insertmacro ${Action} XSD markup
  !insertmacro ${Action} XSL markup
  !insertmacro ${Action} XSLT markup
  !insertmacro ${Action} YAML config
  !insertmacro ${Action} YML config
  !insertmacro ${Action} ZIG code
  !insertmacro ${Action} ZON code
  !insertmacro ${Action} ZSH script
!macroend

; Types earlier versions registered: unregistered on install and uninstall, so upgrading also repairs
; them. Installing over an older version leaves its registry entries for types no longer listed.
!macro ForEachRetiredFileType Action
  !insertmacro ${Action} BAT file
  !insertmacro ${Action} CMD file
!macroend

; The inlay.<type> ProgID is not listed under any type. Earlier versions listed it in the type's
; OpenWithProgids, and a user who then chose inlay as the default program has a choice that names
; this ProgID; keeping it keeps that choice working.
; The ProgID carries the type's own document icon. Explorer shows it for a type whose chosen program
; is this ProgID; a choice made through "Open with" names inlay.exe instead and shows the plain
; document icon of Applications\inlay.exe, not the program icon.
!macro RegisterFileType Type Icon
  WriteRegStr HKCU "Software\Classes\Applications\inlay.exe\SupportedTypes" ".${Type}" ""
  WriteRegStr HKCU "Software\Classes\inlay.${Type}" "" "${Type} File"
  WriteRegStr HKCU "Software\Classes\inlay.${Type}\DefaultIcon" "" "$INSTDIR\icons\${Icon}.ico"
  WriteRegStr HKCU "Software\Classes\inlay.${Type}\shell\open\command" "" '"$INSTDIR\inlay.exe" "%1"'
!macroend

; Earlier versions added "Open with Inlay" to each type under SystemFileAssociations. The context
; menu is now one entry for all files (RegisterContextMenu), so the per-type verbs are removed.
!macro RemoveFileTypeVerb Type Icon
  DeleteRegKey HKCU "Software\Classes\SystemFileAssociations\.${Type}\shell\inlay"
  DeleteRegKey /ifempty HKCU "Software\Classes\SystemFileAssociations\.${Type}\shell"
  DeleteRegKey /ifempty HKCU "Software\Classes\SystemFileAssociations\.${Type}"
!macroend

; Removes the entry earlier versions added to the type's OpenWithProgids. A new handler listed there
; makes Windows ask which program to use the next time such a file is opened.
!macro UnlistFileType Type Icon
  DeleteRegValue HKCU "Software\Classes\.${Type}\OpenWithProgids" "inlay.${Type}"
  DeleteRegKey /ifempty HKCU "Software\Classes\.${Type}\OpenWithProgids"
  DeleteRegKey /ifempty HKCU "Software\Classes\.${Type}"
!macroend

; Lists the ProgID under the type, on the user's request (the optional "file types" section). The
; type's default program is not changed; choosing inlay for it then shows the type's document icon.
!macro ListFileType Type Icon
  WriteRegStr HKCU "Software\Classes\.${Type}\OpenWithProgids" "inlay.${Type}" ""
!macroend

!macro UnregisterFileType Type Icon
  !insertmacro RemoveFileTypeVerb ${Type} ${Icon}
  !insertmacro UnlistFileType ${Type} ${Icon}
  DeleteRegKey HKCU "Software\Classes\inlay.${Type}"
!macroend

; .inlay-project is Inlay's own project file: the extension opens with inlay by default. Nothing else
; claims it, so Windows does not ask which program to use.
!macro RegisterProjectType
  WriteRegStr HKCU "Software\Classes\.inlay-project" "" "inlay.INLAY-PROJECT"
!macroend

; Removes the default program only while it is still inlay.
!macro UnregisterProjectType
  ReadRegStr $0 HKCU "Software\Classes\.inlay-project" ""
  StrCmp $0 "inlay.INLAY-PROJECT" 0 +2
    DeleteRegValue HKCU "Software\Classes\.inlay-project" ""
  DeleteRegKey /ifempty HKCU "Software\Classes\.inlay-project"
!macroend

; "Open in Inlay" on a folder and on the empty space inside one (also the desktop); %V is that folder.
!macro RegisterFolderVerb Key
  WriteRegStr HKCU "Software\Classes\${Key}\shell\inlay" "" "$(OpenFolderVerb)"
  WriteRegStr HKCU "Software\Classes\${Key}\shell\inlay" "Icon" "$INSTDIR\inlay.exe,0"
  WriteRegStr HKCU "Software\Classes\${Key}\shell\inlay\command" "" '"$INSTDIR\inlay.exe" "%V"'
!macroend

!macro UnregisterFolderVerb Key
  DeleteRegKey HKCU "Software\Classes\${Key}\shell\inlay"
!macroend

; The Explorer context menu: one "Open with Inlay" for every file, under the * class, which leaves
; each type's default program alone, and "Open in Inlay" on a folder and on the empty space inside
; one (also the desktop), where %V is that folder. Windows 11 shows them under "Show more options".
; Inlay's settings write the same keys, so the entries can be turned off and on there.
!macro RegisterContextMenu
  WriteRegStr HKCU "Software\Classes\*\shell\inlay" "" "$(OpenFileVerb)"
  WriteRegStr HKCU "Software\Classes\*\shell\inlay" "Icon" "$INSTDIR\inlay.exe,0"
  WriteRegStr HKCU "Software\Classes\*\shell\inlay\command" "" '"$INSTDIR\inlay.exe" "%1"'
  !insertmacro RegisterFolderVerb "Directory"
  !insertmacro RegisterFolderVerb "Directory\Background"
!macroend

!macro UnregisterContextMenu
  DeleteRegKey HKCU "Software\Classes\*\shell\inlay"
  !insertmacro UnregisterFolderVerb "Directory"
  !insertmacro UnregisterFolderVerb "Directory\Background"
!macroend

; The inlay: URL scheme: inlay://file/<absolute path>[:line[:column]] opens a file or folder in inlay,
; which receives the whole link as its argument.
!macro RegisterUrlScheme
  WriteRegStr HKCU "Software\Classes\inlay" "" "URL:Inlay"
  WriteRegStr HKCU "Software\Classes\inlay" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\inlay\DefaultIcon" "" "$INSTDIR\inlay.exe,0"
  WriteRegStr HKCU "Software\Classes\inlay\shell\open\command" "" '"$INSTDIR\inlay.exe" "%1"'
!macroend

; SHCNE_ASSOCCHANGED: the shell refreshes its icons and "Open with" lists.
!macro NotifyAssociationsChanged
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; Adds the command-line launchers to the user's Path or removes them. A failure leaves inlay usable.
!macro UpdateUserPath ACTION
  InitPluginsDir
  File "/oname=$PLUGINSDIR\path.ps1" "${SOURCE}\path.ps1"
  nsExec::Exec 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\path.ps1" -Action ${ACTION} -Directory "$INSTDIR\bin"'
  Pop $0
!macroend

; Sets the error flag when NAME in the installation folder cannot be opened for writing, as while
; it runs.
!macro CheckClosed NAME
  IfFileExists "$INSTDIR\${NAME}" 0 +3
    FileOpen $0 "$INSTDIR\${NAME}" a
    FileClose $0
!macroend

; While Inlay runs from the installation folder, inlay.exe and inlay-pty.exe stay open: File would
; stop on them with an error, or skip them in a silent installation and leave a mix of versions,
; and Delete would leave them behind. The terminal helper inlay-pty.exe outlives inlay.exe briefly
; while it closes the shells, so a silent run waits up to 5 s for them and then fails before
; changing anything; an interactive one asks to close Inlay.
!macro WaitForInlay UN
  Function ${UN}WaitForInlay
    StrCpy $1 0
    check:
      ClearErrors
      !insertmacro CheckClosed "inlay.exe"
      !insertmacro CheckClosed "inlay-pty.exe"
      IfErrors 0 closed
      IfSilent 0 ask
      IntOp $1 $1 + 1
      IntCmp $1 20 ask
      Sleep 250
      Goto check
    ask:
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(InlayRunning)" /SD IDCANCEL IDRETRY check
      Abort
    closed:
  FunctionEnd
!macroend
!insertmacro WaitForInlay ""
!insertmacro WaitForInlay "un."

; These files belong to processes that exit shortly after inlay does, so they can still be open:
; inlay-watch inside a WSL distribution, OpenConsole.exe and conpty.dll with a closing terminal.
; Waits up to 5 s; a file that stays open keeps the old copy until the next update.
!macro InstallRetrying NAME
  !define /redef RETRY ${__COUNTER__}
  SetOverwrite try
  StrCpy $1 0
  retry_install_${RETRY}:
    ClearErrors
    File "${SOURCE}\${NAME}"
    IfErrors 0 retry_installed_${RETRY}
    IntOp $1 $1 + 1
    IntCmp $1 20 retry_installed_${RETRY}
    Sleep 250
    Goto retry_install_${RETRY}
  retry_installed_${RETRY}:
  SetOverwrite on
!macroend

!macro DeleteRetrying NAME
  !define /redef RETRY ${__COUNTER__}
  StrCpy $1 0
  retry_delete_${RETRY}:
    Delete "$INSTDIR\${NAME}"
    IfFileExists "$INSTDIR\${NAME}" 0 retry_deleted_${RETRY}
    IntOp $1 $1 + 1
    IntCmp $1 20 retry_deleted_${RETRY}
    Sleep 250
    Goto retry_delete_${RETRY}
  retry_deleted_${RETRY}:
!macroend

Section "Inlay" SEC_MAIN
  SectionIn RO
  Call WaitForInlay
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ; One opened after WaitForInlay fails the installation instead of being skipped.
  AllowSkipFiles off
  File "${SOURCE}\inlay.exe"
  File "${SOURCE}\inlay-pty.exe"
  !ifdef SIGNED_COMPONENTS
    File "${SOURCE}\inlay-pty.sig"
  !endif
  AllowSkipFiles on
  !insertmacro InstallRetrying "OpenConsole.exe"
  !insertmacro InstallRetrying "conpty.dll"
  !insertmacro InstallRetrying "inlay-watch"
  ; Earlier versions installed the remote servers here; inlay now downloads the one a host needs.
  Delete "$INSTDIR\inlay-server-Linux-x86_64"
  Delete "$INSTDIR\inlay-server-Linux-aarch64"
  Delete "$INSTDIR\inlay-server-Darwin-arm64"
  Delete "$INSTDIR\inlay-server-Darwin-x86_64"
  Delete "$INSTDIR\inlay-server-Windows-x86_64"
  Delete "$INSTDIR\inlay-server-Windows-aarch64"
  File "${SOURCE}\inlay.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  File "${SOURCE}\nsis\inlay-installation"
  SetOutPath "$INSTDIR\bin"
  File "${SOURCE}\bin\inlay"
  File "${SOURCE}\bin\inlay.cmd"
  SetOutPath "$INSTDIR\icons"
  File "${SOURCE}\icons\*.ico"
  SetOutPath "$INSTDIR"
  !insertmacro UpdateUserPath "Add"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "DisplayName" "Inlay"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "Publisher" "Inlay"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "DisplayIcon" "$INSTDIR\inlay.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "QuietUninstallString" '$\"$INSTDIR\uninstall.exe$\" /S'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "NoRepair" 1
  ; The Start menu shows a shortcut's file name, and creating Inlay.lnk over an existing inlay.lnk
  ; keeps the existing file name, so any shortcut of that name is removed first.
  Delete "$SMPROGRAMS\inlay.lnk"
  CreateShortcut "$SMPROGRAMS\Inlay.lnk" "$INSTDIR\inlay.exe" "" "$INSTDIR\inlay.ico"
  WriteRegStr HKCU "Software\Classes\Applications\inlay.exe" "FriendlyAppName" "Inlay"
  WriteRegStr HKCU "Software\Classes\Applications\inlay.exe\DefaultIcon" "" "$INSTDIR\icons\file.ico"
  WriteRegStr HKCU "Software\Classes\Applications\inlay.exe\shell\open\command" "" '"$INSTDIR\inlay.exe" "%1"'
  !insertmacro ForEachRetiredFileType UnregisterFileType
  !insertmacro ForEachFileType UnlistFileType
  !insertmacro ForEachFileType RemoveFileTypeVerb
  !insertmacro ForEachFileType RegisterFileType
  !insertmacro RegisterProjectType
  !insertmacro RegisterUrlScheme
  ; App Paths lets Explorer's address bar and the Run dialog resolve inlay to inlay.exe.
  ; Omit the Path value to preserve the launched process's PATH.
  WriteRegStr HKCU "${INLAY_APP_PATH_KEY}" "" "$INSTDIR\inlay.exe"
  ; The optional sections below record the choices again when they are selected.
  !insertmacro UnregisterContextMenu
  WriteRegDWORD HKCU "${INLAY_INSTALL_KEY}" "ContextMenu" 0
  WriteRegDWORD HKCU "${INLAY_INSTALL_KEY}" "FileTypes" 0
  !insertmacro NotifyAssociationsChanged
SectionEnd

; Off by default in a new installation.
Section /o "$(ContextMenuSection)" SEC_CONTEXT_MENU
  !insertmacro RegisterContextMenu
  WriteRegDWORD HKCU "${INLAY_INSTALL_KEY}" "ContextMenu" 1
  !insertmacro NotifyAssociationsChanged
SectionEnd

; On by default in a new installation. A handler listed under a type makes Windows ask once which
; program to use.
Section "$(FileTypesSection)" SEC_FILE_TYPES
  !insertmacro ForEachFileType ListFileType
  WriteRegDWORD HKCU "${INLAY_INSTALL_KEY}" "FileTypes" 1
  !insertmacro NotifyAssociationsChanged
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_CONTEXT_MENU} "$(ContextMenuText)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_FILE_TYPES} "$(FileTypesText)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; The earlier choices are kept: updates run silently and show no page. /FILETYPES=1 or /FILETYPES=0
; and /CONTEXTMENU=1 or /CONTEXTMENU=0 on the command line, before /D, set them for a silent
; installation. If choices are missing, recover them from the existing shell registrations.
Function .onInit
  ReadRegStr $3 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay" "DisplayName"
  ${GetParameters} $1

  ReadRegDWORD $0 HKCU "${INLAY_INSTALL_KEY}" "ContextMenu"
  StrCmp $0 "" 0 context_menu_recorded
  StrCmp $3 "" context_menu_recorded
  ReadRegStr $2 HKCU "Software\Classes\*\shell\inlay\command" ""
  StrCmp $2 "" context_menu_recorded
  StrCpy $0 "1"
  context_menu_recorded:
  ClearErrors
  ${GetOptions} $1 "/CONTEXTMENU=" $2
  IfErrors context_menu_decided
  StrCpy $0 $2
  context_menu_decided:
  StrCmp $0 "1" 0 context_menu_done
  !insertmacro SelectSection ${SEC_CONTEXT_MENU}
  context_menu_done:

  ReadRegDWORD $0 HKCU "${INLAY_INSTALL_KEY}" "FileTypes"
  StrCmp $0 "" 0 file_types_recorded
  StrCmp $3 "" file_types_recorded
  ClearErrors
  ReadRegStr $2 HKCU "Software\Classes\.JSON\OpenWithProgids" "inlay.JSON"
  IfErrors 0 file_types_recorded
  StrCpy $0 "0"
  file_types_recorded:
  ClearErrors
  ${GetOptions} $1 "/FILETYPES=" $2
  IfErrors file_types_decided
  StrCpy $0 $2
  file_types_decided:
  StrCmp $0 "0" 0 file_types_done
  !insertmacro UnselectSection ${SEC_FILE_TYPES}
  file_types_done:
FunctionEnd

Section "Uninstall"
  Call un.WaitForInlay
  SetShellVarContext current
  Delete "$SMPROGRAMS\Inlay.lnk"
  Delete "$INSTDIR\inlay.exe"
  Delete "$INSTDIR\inlay-pty.exe"
  Delete "$INSTDIR\inlay-pty.sig"
  !insertmacro DeleteRetrying "OpenConsole.exe"
  !insertmacro DeleteRetrying "conpty.dll"
  !insertmacro DeleteRetrying "inlay-watch"
  Delete "$INSTDIR\inlay.ico"
  Delete "$INSTDIR\inlay-installation"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\uninstall.exe"
  !insertmacro UpdateUserPath "Remove"
  Delete "$INSTDIR\bin\inlay"
  Delete "$INSTDIR\bin\inlay.cmd"
  RMDir "$INSTDIR\bin"
  Delete "$INSTDIR\icons\*.ico"
  RMDir "$INSTDIR\icons"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${INLAY_INSTALL_KEY}"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\inlay"
  !insertmacro ForEachFileType UnregisterFileType
  !insertmacro UnregisterProjectType
  !insertmacro ForEachRetiredFileType UnregisterFileType
  !insertmacro UnregisterContextMenu
  DeleteRegKey HKCU "Software\Classes\Applications\inlay.exe"
  DeleteRegKey HKCU "Software\Classes\inlay"
  DeleteRegKey HKCU "${INLAY_APP_PATH_KEY}"
  !insertmacro NotifyAssociationsChanged
SectionEnd
