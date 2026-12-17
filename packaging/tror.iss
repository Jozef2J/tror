#define Version GetEnv("TROR_VERSION")

[Setup]
AppId={{8F3B6C1E-5C0A-4E4B-9A55-7A6B1C0D2E11}
AppName=TrorPad
AppVersion={#Version}
AppVerName=TrorPad
AppPublisher=Jozef2J
AppPublisherURL=https://github.com/Jozef2J/tror
DefaultDirName={autopf}\TrorPad
DefaultGroupName=TrorPad
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\trorpad.exe
OutputDir=..
OutputBaseFilename=trorpad-setup
SetupIconFile=..\assets\tror.ico
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
UsePreviousPrivileges=yes
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
ru.MenuTask=Пункт «Открыть в TrorPad» в меню файлов и папок
en.MenuTask="Open in TrorPad" entry in the file and folder menu
ru.AssocTask=Выбрать все
en.AssocTask=Select all
ru.AssocGroup=Ассоциации файлов:
en.AssocGroup=File associations:
ru.OpenIn=Открыть в TrorPad
en.OpenIn=Open in TrorPad
ru.FileType=Файл %1
en.FileType=%1 file
ru.AskSettings=Удалить настройки TrorPad (тема, раскладка панелей, недавние файлы, сочетания клавиш)?
en.AskSettings=Delete TrorPad settings (theme, panel layout, recent files, shortcuts)?
ru.AskProfiles=Удалить профили подключений (хосты SFTP/FTP, базы данных, консоль) и сохранённые пароли?
en.AskProfiles=Delete connection profiles (SFTP/FTP hosts, databases, console) and saved passwords?
ru.AskData=Удалить остальные данные (история запросов, несохранённые правки, резервные копии, плагины)?
en.AskData=Delete other data (query history, unsaved edits, backups, plugins)?

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
Name: "menu"; Description: "{cm:MenuTask}"
Name: "assoc"; Description: "{cm:AssocTask}"; GroupDescription: "{cm:AssocGroup}"; Flags: unchecked
Name: "assoc\cfg"; Description: ".cfg"
Name: "assoc\conf"; Description: ".conf"
Name: "assoc\css"; Description: ".css"
Name: "assoc\csv"; Description: ".csv"
Name: "assoc\env"; Description: ".env"
Name: "assoc\htm"; Description: ".htm"
Name: "assoc\html"; Description: ".html"
Name: "assoc\ini"; Description: ".ini"
Name: "assoc\js"; Description: ".js"
Name: "assoc\json"; Description: ".json"
Name: "assoc\log"; Description: ".log"
Name: "assoc\md"; Description: ".md"
Name: "assoc\php"; Description: ".php"
Name: "assoc\phtml"; Description: ".phtml"
Name: "assoc\py"; Description: ".py"
Name: "assoc\scss"; Description: ".scss"
Name: "assoc\sh"; Description: ".sh"
Name: "assoc\sql"; Description: ".sql"
Name: "assoc\svg"; Description: ".svg"
Name: "assoc\tpl"; Description: ".tpl"
Name: "assoc\ts"; Description: ".ts"
Name: "assoc\twig"; Description: ".twig"
Name: "assoc\txt"; Description: ".txt"
Name: "assoc\xml"; Description: ".xml"
Name: "assoc\yaml"; Description: ".yaml"
Name: "assoc\yml"; Description: ".yml"

[InstallDelete]
Type: files; Name: "{app}\tror.exe"
Type: files; Name: "{app}\tror.old"
Type: files; Name: "{autoprograms}\Tror.lnk"
Type: files; Name: "{autodesktop}\Tror.lnk"

[Files]
Source: "..\target\release\trorpad.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\filetypes\*.ico"; DestDir: "{app}\filetypes"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\TrorPad"; Filename: "{app}\trorpad.exe"
Name: "{autodesktop}\TrorPad"; Filename: "{app}\trorpad.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\*\shell\Tror"; Flags: deletekey dontcreatekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\Tror"; Flags: deletekey dontcreatekey
Root: HKA; Subkey: "Software\Classes\*\shell\TrorPad"; ValueType: string; ValueData: "{cm:OpenIn}"; Flags: uninsdeletekey; Tasks: menu
Root: HKA; Subkey: "Software\Classes\*\shell\TrorPad"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\trorpad.exe"; Tasks: menu
Root: HKA; Subkey: "Software\Classes\*\shell\TrorPad\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""; Tasks: menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\TrorPad"; ValueType: string; ValueData: "{cm:OpenIn}"; Flags: uninsdeletekey; Tasks: menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\TrorPad"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\trorpad.exe"; Tasks: menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\TrorPad\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""; Tasks: menu

Root: HKA; Subkey: "Software\Classes\TrorPad.File"; ValueType: string; ValueData: "{cm:FileType,TrorPad}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.File\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\txt.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.File\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "TrorPad"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\TrorPad.txt"; ValueType: string; ValueData: "{cm:FileType,TXT}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.txt\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\txt.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.txt\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.txt\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.txt\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.txt"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\txt
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".txt"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.txt"; ValueType: string; ValueData: "TrorPad.txt"; Flags: uninsdeletevalue; Tasks: assoc\txt; Check: NoHandler('.txt')
Root: HKA; Subkey: "Software\Classes\TrorPad.log"; ValueType: string; ValueData: "{cm:FileType,LOG}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.log\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\log.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.log\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.log\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.log\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.log"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\log
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".log"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.log"; ValueType: string; ValueData: "TrorPad.log"; Flags: uninsdeletevalue; Tasks: assoc\log; Check: NoHandler('.log')
Root: HKA; Subkey: "Software\Classes\TrorPad.md"; ValueType: string; ValueData: "{cm:FileType,MD}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.md\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\md.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.md\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.md"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\md
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".md"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.md"; ValueType: string; ValueData: "TrorPad.md"; Flags: uninsdeletevalue; Tasks: assoc\md; Check: NoHandler('.md')
Root: HKA; Subkey: "Software\Classes\TrorPad.ini"; ValueType: string; ValueData: "{cm:FileType,INI}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.ini\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\ini.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.ini\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.ini\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.ini\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.ini"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\ini
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".ini"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.ini"; ValueType: string; ValueData: "TrorPad.ini"; Flags: uninsdeletevalue; Tasks: assoc\ini; Check: NoHandler('.ini')
Root: HKA; Subkey: "Software\Classes\TrorPad.cfg"; ValueType: string; ValueData: "{cm:FileType,CFG}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.cfg\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\cfg.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.cfg\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.cfg\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.cfg\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.cfg"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\cfg
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".cfg"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.cfg"; ValueType: string; ValueData: "TrorPad.cfg"; Flags: uninsdeletevalue; Tasks: assoc\cfg; Check: NoHandler('.cfg')
Root: HKA; Subkey: "Software\Classes\TrorPad.conf"; ValueType: string; ValueData: "{cm:FileType,CONF}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.conf\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\conf.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.conf\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.conf\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.conf\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.conf"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\conf
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".conf"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.conf"; ValueType: string; ValueData: "TrorPad.conf"; Flags: uninsdeletevalue; Tasks: assoc\conf; Check: NoHandler('.conf')
Root: HKA; Subkey: "Software\Classes\TrorPad.env"; ValueType: string; ValueData: "{cm:FileType,ENV}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.env\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\env.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.env\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.env\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.env\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.env"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\env
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".env"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.env"; ValueType: string; ValueData: "TrorPad.env"; Flags: uninsdeletevalue; Tasks: assoc\env; Check: NoHandler('.env')
Root: HKA; Subkey: "Software\Classes\TrorPad.html"; ValueType: string; ValueData: "{cm:FileType,HTML}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.html\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\html.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.html\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.html\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.html\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.html"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\html
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".html"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.html"; ValueType: string; ValueData: "TrorPad.html"; Flags: uninsdeletevalue; Tasks: assoc\html; Check: NoHandler('.html')
Root: HKA; Subkey: "Software\Classes\TrorPad.htm"; ValueType: string; ValueData: "{cm:FileType,HTM}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.htm\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\htm.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.htm\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.htm\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.htm\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.htm"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\htm
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".htm"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.htm"; ValueType: string; ValueData: "TrorPad.htm"; Flags: uninsdeletevalue; Tasks: assoc\htm; Check: NoHandler('.htm')
Root: HKA; Subkey: "Software\Classes\TrorPad.css"; ValueType: string; ValueData: "{cm:FileType,CSS}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.css\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\css.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.css\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.css\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.css\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.css"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\css
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".css"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.css"; ValueType: string; ValueData: "TrorPad.css"; Flags: uninsdeletevalue; Tasks: assoc\css; Check: NoHandler('.css')
Root: HKA; Subkey: "Software\Classes\TrorPad.scss"; ValueType: string; ValueData: "{cm:FileType,SCSS}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.scss\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\scss.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.scss\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.scss\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.scss\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.scss"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\scss
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".scss"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.scss"; ValueType: string; ValueData: "TrorPad.scss"; Flags: uninsdeletevalue; Tasks: assoc\scss; Check: NoHandler('.scss')
Root: HKA; Subkey: "Software\Classes\TrorPad.js"; ValueType: string; ValueData: "{cm:FileType,JS}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.js\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\js.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.js\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.js\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.js\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.js"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\js
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".js"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.js"; ValueType: string; ValueData: "TrorPad.js"; Flags: uninsdeletevalue; Tasks: assoc\js; Check: NoHandler('.js')
Root: HKA; Subkey: "Software\Classes\TrorPad.ts"; ValueType: string; ValueData: "{cm:FileType,TS}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.ts\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\ts.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.ts\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.ts\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.ts\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.ts"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\ts
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".ts"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.ts"; ValueType: string; ValueData: "TrorPad.ts"; Flags: uninsdeletevalue; Tasks: assoc\ts; Check: NoHandler('.ts')
Root: HKA; Subkey: "Software\Classes\TrorPad.json"; ValueType: string; ValueData: "{cm:FileType,JSON}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.json\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\json.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.json\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.json\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.json\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.json"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\json
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".json"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.json"; ValueType: string; ValueData: "TrorPad.json"; Flags: uninsdeletevalue; Tasks: assoc\json; Check: NoHandler('.json')
Root: HKA; Subkey: "Software\Classes\TrorPad.xml"; ValueType: string; ValueData: "{cm:FileType,XML}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.xml\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\xml.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.xml\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.xml\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.xml\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.xml"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\xml
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".xml"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.xml"; ValueType: string; ValueData: "TrorPad.xml"; Flags: uninsdeletevalue; Tasks: assoc\xml; Check: NoHandler('.xml')
Root: HKA; Subkey: "Software\Classes\TrorPad.svg"; ValueType: string; ValueData: "{cm:FileType,SVG}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.svg\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\svg.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.svg\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.svg\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.svg\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.svg"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\svg
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".svg"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.svg"; ValueType: string; ValueData: "TrorPad.svg"; Flags: uninsdeletevalue; Tasks: assoc\svg; Check: NoHandler('.svg')
Root: HKA; Subkey: "Software\Classes\TrorPad.php"; ValueType: string; ValueData: "{cm:FileType,PHP}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.php\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\php.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.php\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.php\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.php\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.php"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\php
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".php"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.php"; ValueType: string; ValueData: "TrorPad.php"; Flags: uninsdeletevalue; Tasks: assoc\php; Check: NoHandler('.php')
Root: HKA; Subkey: "Software\Classes\TrorPad.phtml"; ValueType: string; ValueData: "{cm:FileType,PHTML}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.phtml\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\phtml.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.phtml\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.phtml\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.phtml\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.phtml"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\phtml
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".phtml"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.phtml"; ValueType: string; ValueData: "TrorPad.phtml"; Flags: uninsdeletevalue; Tasks: assoc\phtml; Check: NoHandler('.phtml')
Root: HKA; Subkey: "Software\Classes\TrorPad.tpl"; ValueType: string; ValueData: "{cm:FileType,TPL}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.tpl\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\tpl.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.tpl\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.tpl\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.tpl\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.tpl"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\tpl
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".tpl"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.tpl"; ValueType: string; ValueData: "TrorPad.tpl"; Flags: uninsdeletevalue; Tasks: assoc\tpl; Check: NoHandler('.tpl')
Root: HKA; Subkey: "Software\Classes\TrorPad.twig"; ValueType: string; ValueData: "{cm:FileType,TWIG}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.twig\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\twig.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.twig\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.twig\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.twig\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.twig"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\twig
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".twig"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.twig"; ValueType: string; ValueData: "TrorPad.twig"; Flags: uninsdeletevalue; Tasks: assoc\twig; Check: NoHandler('.twig')
Root: HKA; Subkey: "Software\Classes\TrorPad.sh"; ValueType: string; ValueData: "{cm:FileType,SH}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.sh\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\sh.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.sh\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.sh\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.sh\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.sh"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\sh
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".sh"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.sh"; ValueType: string; ValueData: "TrorPad.sh"; Flags: uninsdeletevalue; Tasks: assoc\sh; Check: NoHandler('.sh')
Root: HKA; Subkey: "Software\Classes\TrorPad.py"; ValueType: string; ValueData: "{cm:FileType,PY}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.py\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\py.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.py\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.py\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.py\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.py"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\py
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".py"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.py"; ValueType: string; ValueData: "TrorPad.py"; Flags: uninsdeletevalue; Tasks: assoc\py; Check: NoHandler('.py')
Root: HKA; Subkey: "Software\Classes\TrorPad.sql"; ValueType: string; ValueData: "{cm:FileType,SQL}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.sql\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\sql.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.sql\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.sql\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.sql\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.sql"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\sql
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".sql"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.sql"; ValueType: string; ValueData: "TrorPad.sql"; Flags: uninsdeletevalue; Tasks: assoc\sql; Check: NoHandler('.sql')
Root: HKA; Subkey: "Software\Classes\TrorPad.yml"; ValueType: string; ValueData: "{cm:FileType,YML}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.yml\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\yml.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.yml\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.yml\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.yml\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.yml"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\yml
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".yml"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.yml"; ValueType: string; ValueData: "TrorPad.yml"; Flags: uninsdeletevalue; Tasks: assoc\yml; Check: NoHandler('.yml')
Root: HKA; Subkey: "Software\Classes\TrorPad.yaml"; ValueType: string; ValueData: "{cm:FileType,YAML}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.yaml\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\yaml.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.yaml\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.yaml\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.yaml\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.yaml"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\yaml
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".yaml"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.yaml"; ValueType: string; ValueData: "TrorPad.yaml"; Flags: uninsdeletevalue; Tasks: assoc\yaml; Check: NoHandler('.yaml')
Root: HKA; Subkey: "Software\Classes\TrorPad.csv"; ValueType: string; ValueData: "{cm:FileType,CSV}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\TrorPad.csv\DefaultIcon"; ValueType: string; ValueData: "{app}\filetypes\csv.ico"
Root: HKA; Subkey: "Software\Classes\TrorPad.csv\shell\open\command"; ValueType: string; ValueData: """{app}\trorpad.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.csv\OpenWithProgids"; ValueType: none; ValueName: "TrorPad.File"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\.csv\OpenWithProgids"; ValueType: string; ValueName: "TrorPad.csv"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc\csv
Root: HKA; Subkey: "Software\Classes\Applications\trorpad.exe\SupportedTypes"; ValueType: string; ValueName: ".csv"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.csv"; ValueType: string; ValueData: "TrorPad.csv"; Flags: uninsdeletevalue; Tasks: assoc\csv; Check: NoHandler('.csv')

[Run]
Filename: "{app}\trorpad.exe"; Description: "{cm:LaunchProgram,TrorPad}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\trorpad.exe"; Flags: nowait runasoriginaluser; Check: WizardSilent


[Code]
function NoHandler(Ext: String): Boolean;
var
  Value: String;
begin
  Result := not RegQueryStringValue(HKCR, Ext, '', Value) or (Value = '') or (Value = 'TrorPad.File') or (Value = 'TrorPad' + Ext);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
  Code: Integer;
  Settings, Profiles, Data: Boolean;
begin
  if (CurUninstallStep <> usUninstall) or UninstallSilent then
    Exit;
  Dir := ExpandConstant('{userappdata}\Tror\data');
  if not DirExists(Dir) then
    Exit;
  Settings := MsgBox(CustomMessage('AskSettings'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  Profiles := MsgBox(CustomMessage('AskProfiles'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  Data := MsgBox(CustomMessage('AskData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  if Profiles then
  begin
    Exec(ExpandConstant('{app}\trorpad.exe'), '--forget-passwords', '', SW_HIDE, ewWaitUntilTerminated, Code);
    DeleteFile(Dir + '\connections.json');
  end;
  if Settings then
    DeleteFile(Dir + '\app.ron');
  if Data then
  begin
    DeleteFile(Dir + '\db_history.json');
    DelTree(Dir + '\recover', True, True, True);
    DelTree(Dir + '\plugins', True, True, True);
    DelTree(Dir + '\backups', True, True, True);
  end;
  if Settings and Profiles and Data then
    DelTree(ExpandConstant('{userappdata}\Tror'), True, True, True);
end;
