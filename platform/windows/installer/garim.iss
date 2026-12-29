; SPDX-License-Identifier: GPL-3.0-or-later
;
; Garim's setup program for Windows (Inno Setup 6.7). One per architecture:
; the x64 one installs the x86 and the x64 filter, the arm64 one the x86
; filter and the Arm64X one. scripts/package.ps1 stages the files and
; compiles this script with:
;   AppVersion        x.y.z (x.y.z-test with TestHooks)
;   Arch              x64 | arm64
;   StageDir          the staged installation
;   RuntimeMinMajor,
;   RuntimeMinMinor   the Microsoft C++ runtime version onnxruntime.dll needs
;   MessagesFile      Setup's languages and sentences, generated from
;                     i18n/*/installer.ftl and the installed Inno Setup's
;                     language files
;   TestHooks         (test builds only) lets the tests redirect the runtime
;                     check to keys they plant and the Program Files check to
;                     a directory they made, stand in for what Restart
;                     Manager reports, point the runtime's download at an
;                     address of their own, stand in for the exit code of
;                     Microsoft's installer, run the rule for Microsoft's
;                     package on a file of their choice, compare the
;                     signer's name with another (never the root), stand
;                     in for Inno Setup's non-elevated first process and
;                     shorten the wait for Garim's end in the update mode,
;                     and adds log lines of their own (among them the
;                     length of the page's text)
; and names the output with ISCC's /F. Garim Camera's class id is not among
; them: the script holds it, and a build given Clsid is refused.
;
; What it does: installs into C:\Program Files\Garim and nowhere else,
; registers both filters through the regsvr32 of their architecture, reads
; both registry views back before the installation can no longer be rolled
; back, adds one Start-menu entry for every user, and starts no program of
; Garim's except in an update started by Garim (below). A run with a
; window first shows a page that says what Setup does, in Garim's
; sentences, with the address of Garim's privacy statement as text; a
; silent run has no page. When Microsoft's
; C++ runtime is missing, a run with a window offers a button; only after
; the user presses it does Setup download
; Microsoft's package from Microsoft's address, copy it into a directory
; of its own under Program Files, run it there if it is Microsoft's
; redistributable, and remove that directory (ADR-0010's amendment of
; 2026-12-08, ADR-0027). A silent run never downloads.
; Before it writes anything it refuses, with exit code 7 and a line
; "garim-refusal: <token>" in the log the caller asked for: a command line
; that asks Setup to close programs (close-applications), a directory other
; than the fixed one (dir), a directory, or one under it, that someone
; other than an administrator could have made or that is a junction or a
; link (acl), a missing or older Microsoft C++
; runtime (runtime-missing), a version lower than the installed one
; (downgrade), and the host or a filter held by a running program
; (in-use), with a line "garim-holders: <value>" that names the holding
; programs of the user's own session. The uninstaller refuses in-use the
; same way, before it removes anything, with exit code 1. No program is
; ever closed. No log is written unless /LOG is given.
;
; An update started by Garim (ADR-0027, ADR-0029, ADR-0010): Garim passes
; /GARIMUPDATE=<event name> and /GARIMHOST=<its process id> in a silent run
; with /SUPPRESSMSGBOXES. Setup takes that mode only when it also has a
; non-elevated first process (UpdateMode); otherwise the switches mean
; nothing. In the mode it refuses update-arguments when the two are not
; whole, right after close-applications; after the downgrade check it
; probes the two filters (in-use, naming nobody), then, only for a process
; of its own session whose program is the installed host, sets Garim's
; event and waits up to 30 seconds for that process to end
; (host-not-asked, host-stayed), and probes all three files as above.
; Garim closes itself when its event is set; Setup closes nothing. When it
; has set the event, Setup starts {app}\garim-app.exe
; --update-outcome=installed|in-use|held-by-garim|failed at its end,
; through Inno Setup's non-elevated first process (StartGarimAfterUpdate).

#if VER < EncodeVer(6,7,1)
  #error Inno Setup 6.7.1 or later is required
#endif
; The update mode rests on Inno Setup's own parameter /SPAWNWND= and on
; how ExecAsOriginalUser uses it, read at tag is-6_7_1 and found the same
; in 6.7.2, 6.7.3 and 6.7.4; a newer Inno Setup is refused until it has
; been read too.
#if VER >= EncodeVer(6,7,5)
  #error Inno Setup above 6.7.4 has not been read for the update mode: the mode trusts Inno's /SPAWNWND= parameter (garim.iss, UpdateMode). Compare Setup.MainFunc.pas (RespawnSetupElevated, the parameter parse, ExpandParamConst) and Setup.SpawnClient.pas with tag is-6_7_4, run the update row on a logged-on desktop, then raise this bound.
#endif

#ifndef AppVersion
  #error AppVersion is not defined
#endif
#ifndef Arch
  #error Arch is not defined
#endif
#ifndef StageDir
  #error StageDir is not defined
#endif
; Garim Camera's class id, a copy of GARIM_CAMERA_CLSID_TEXT in
; src\garim_transport.h (ADR-0021), held equal to it by
; scripts\tests\installer_scripts.tests.ps1. It is not a parameter:
; the script deletes registry keys named by it, and a text handed in
; from outside could name their parent.
#ifdef Clsid
  #error Clsid is not a parameter: garim.iss holds Garim Camera's class id itself
#endif
#define Clsid "{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}"
#ifndef MessagesFile
  #error MessagesFile is not defined
#endif
; /D values are strings; a real major is 14 (package.ps1 refuses any other).
#ifndef RuntimeMinMajor
  #error RuntimeMinMajor is not defined
#endif
#ifndef RuntimeMinMinor
  #error RuntimeMinMinor is not defined
#endif
#if Int(RuntimeMinMajor, -1) < 14
  #error RuntimeMinMajor must be a number, 14 or more
#endif
#if Len(Str(RuntimeMinMinor)) == 0 || Int(RuntimeMinMinor, -1) < 0
  #error RuntimeMinMinor must be a number, 0 or more
#endif
#ifdef TestHooks
  #if RPos("-test", AppVersion) == 0 || RPos("-test", AppVersion) != Len(AppVersion) - 4
    #error TestHooks needs a version ending in -test, so a test build is never taken for a release
  #endif
#endif
; Each part of VersionInfoVersion must be a number from 0 to 65535, so a
; test build's -test is cut off; the fourth part, 0, makes Setup's text
; file version read x.y.z.0.
#ifdef TestHooks
  #define VersionInfoNumbers Copy(AppVersion, 1, Len(AppVersion) - 5) + ".0"
#else
  #define VersionInfoNumbers AppVersion + ".0"
#endif

#if Arch == "x64"
  #define NativeFilter "garim-camera-x64.dll"
#elif Arch == "arm64"
  #define NativeFilter "garim-camera-arm64x.dll"
#else
  #error Arch must be x64 or arm64
#endif

; Garim's AppId. It never changes: Windows finds the installed Garim by it,
; and scripts\check_install.ps1 holds the same value.
#define AppGuid "D2AD5225-D20E-4117-BE88-47D798DA7123"

; Where Garim's privacy statement is, shown as text on the page that says
; what Setup does. An address reads the same in every language, so it is
; not among the sentences of i18n/*/installer.ftl. Setup never opens it.
#define PrivacyAddress "https://github.com/ndotcom/garim/blob/main/docs/privacy.md"

[Setup]
AppId={{{#AppGuid}}
AppName=Garim
AppVersion={#AppVersion}
; Who made Garim, as the macOS bundle's NSHumanReadableCopyright says it
; (platform/macos/HostApp/Info.plist.in; a test keeps the two lines equal).
; The publisher's name and the address are stored in Garim's uninstall
; entry (Publisher, URLInfoAbout), which Windows' lists of installed
; programs read; the classic list shows the address as its help and
; support link. Setup itself never opens the address. The publisher and
; the copyright line are also in the file properties of Setup and its
; uninstaller. No support or updates link, contact, phone, readme or
; comment is set in the entry: the app's About gives the homepage and a
; contact, and nothing behind an updates link would update Garim, which
; has its own check. The year is fixed, as in the macOS line, so a
; tag builds the same line whenever it is built (platform/macos/README.md).
; Setup is not Authenticode-signed, so the name is what the file states
; about itself; Windows has not verified it. Inno Setup reads this script,
; which has no byte order mark, as UTF-8 only while the whole file is
; valid UTF-8 (otherwise as ANSI, with no error); a test holds that.
AppPublisher=Netwalk Studio
AppPublisherURL=https://netwalk.me
AppCopyright=Copyright © 2026 Netwalk Studio. GPL-3.0-or-later.
VersionInfoVersion={#VersionInfoNumbers}
PrivilegesRequired=admin
; The wrong architecture is refused by Setup itself, with exit code 1.
#if Arch == "x64"
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.19044
#elif Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
MinVersion=10.0.22000
#endif
; {commonpf64} is read from the registry, not from the environment. /DIR=,
; /LOADINF= and the previous directory are refused in PrepareToInstall.
DefaultDirName={commonpf64}\Garim
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableWelcomePage=yes
; A program holding a filter is never closed for it.
CloseApplications=no
RestartApplications=no
WizardStyle=modern dynamic
ShowLanguageDialog=no
; Setup shows no language dialog, so a language stored by an earlier
; install is an older detection, not a choice: each run, an update's
; included, follows Windows (Setup.MainFunc.pas L3640-3652 at tag is-6_7_1
; is what yes would do).
UsePreviousLanguage=no
CreateUninstallRegKey=RegistrationReadBack
; A second Setup started while one runs asks to close the first (in a
; silent run with /SUPPRESSMSGBOXES it answers Cancel and exits with 1).
; Global\ covers Setups in other sessions.
SetupMutex=GarimSetup,Global\GarimSetup
; One icon for Setup, its uninstaller and the entry under Installed apps,
; the app's own, as VS Code's and WezTerm's Inno Setup scripts do. Setting
; SetupIconFile replaces the engine's built-in icon, its dark-mode one too.
; The path is relative to this script's directory, Inno Setup's source
; directory. The Start-menu entry has no IconFilename: it takes the icon
; garim-app.exe carries (crates/garim-app/build.rs).
SetupIconFile=..\..\..\assets\icon\garim.ico
UninstallDisplayIcon={app}\garim-app.exe

; Setup's languages ([Languages]), Garim's sentences in each
; ([CustomMessages]) and the two messages of Inno Setup's own that Garim
; changes ([Messages]: WindowsVersionNotSupported by Arch, the /DArch=
; define required and checked above, and ErrorRegSvr32Failed), all
; generated by
; scripts\installer_messages.ps1. ErrorRegSvr32Failed keeps Inno Setup's
; text, which the generator reads from the installed Inno Setup's own file
; for the language, so no translation of Inno Setup's is copied here.
#include MessagesFile

[Files]
; The filters first: the copy walks this list in order, so a filter loaded
; after the in-use check meets Inno Setup's own in-use handling before the
; host and ONNX Runtime are replaced. Registrations run after every copy,
; in this order (x86 first): at tag is-6_7_1, Setup.Install.pas
; L1283-1301 (each copied server is added to the list in this order) and
; L2850-2851, L2882-2886 (all copies, then the registrations).
Source: "{#StageDir}\filters\garim-camera-x86.dll"; DestDir: "{app}\filters"; Flags: ignoreversion regserver 32bit
Source: "{#StageDir}\filters\{#NativeFilter}"; DestDir: "{app}\filters"; Flags: ignoreversion regserver 64bit
Source: "{#StageDir}\*"; DestDir: "{app}"; Excludes: "\filters\*"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{commonprograms}\Garim"; Filename: "{app}\garim-app.exe"

[UninstallDelete]
; Left by a copy that was interrupted.
Type: files; Name: "{app}\*.tmp"
Type: files; Name: "{app}\filters\*.tmp"

[Code]
const
  UninstallKey = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1';
  ClassId = '{#Clsid}';
  // The two keys of Garim Camera are these prefixes and the class id,
  // joined in one place (ClassKey, CategoryEntry).
  ClassKeyPrefix = 'SOFTWARE\Classes\CLSID\';
  CategoryEntryPrefix = 'SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\';
  NativeFilter = '{#NativeFilter}';
  RuntimeMinMajor = {#RuntimeMinMajor};
  RuntimeMinMinor = {#RuntimeMinMinor};
  // Microsoft documents this key and its DWORD values Major and Minor
  // ("Redistribute Visual C++ files"); the subkey is the architecture.
  RuntimeKeyPrefix = 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes';
  RuntimeArch = '{#Arch}';
  // Microsoft's permalinks ("Latest supported Visual C++ Redistributable
  // downloads"). Setup shows the address, and requests it only from the
  // runtime page's button (DownloadRuntime). RuntimeArchName is how the
  // package's version resource names the architecture.
#if Arch == "arm64"
  RuntimeAddress = 'https://aka.ms/vc14/vc_redist.arm64.exe';
  RuntimeArchName = 'Arm64';
#else
  RuntimeAddress = 'https://aka.ms/vc14/vc_redist.x64.exe';
  RuntimeArchName = 'x64';
#endif
  // The downloaded package's name in {tmp} and in the run directory.
  RuntimeFileName = 'vc_redist.exe';
  // The run directory: this, then 16 random hex digits, in Program Files.
  RunDirPrefix = 'Garim Setup ';
  // Today's packages are 12 and 19 MB.
  MaxRuntimeBytes = 67108864;
  CopyChunkBytes = 65536;
  GENERIC_READ = $80000000;
  // Read sharing only: while Setup holds the source, nobody can write,
  // replace or delete it.
  FILE_SHARE_READ = 1;
  CREATE_NEW = 1;
  FILE_FLAG_OPEN_REPARSE_POINT = $00200000;
  FILE_TYPE_DISK = 1;
  GPTR = $0040;
  // WinVerifyTrust (Microsoft, "WINTRUST_DATA structure"): no window, no
  // revocation check, a file, verify then close. "To ensure the
  // WinVerifyTrust function does not attempt any network retrieval when
  // verifying code signatures, WTD_CACHE_ONLY_URL_RETRIEVAL must be set".
  WTD_UI_NONE = 2;
  WTD_REVOKE_NONE = 0;
  WTD_CHOICE_FILE = 1;
  WTD_STATEACTION_VERIFY = 1;
  WTD_STATEACTION_CLOSE = 2;
  WTD_CACHE_ONLY_URL_RETRIEVAL = $1000;
  WintrustDataBytes = 52;
  WintrustFileInfoBytes = 16;
  // CRYPT_PROVIDER_SGNR as a 32-bit process sees it: pChainContext follows
  // cbStruct, a FILETIME and seven four-byte fields.
  SignerChainOffset = 40;
  SignerMinBytes = 44;
  // Microsoft, "CertVerifyCertificateChainPolicy function": the policy
  // CERT_CHAIN_POLICY_MICROSOFT_ROOT "checks the last element of the first
  // simple chain for a Microsoft root public key"; the flag
  // MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG "causes
  // this function to instead check for the Microsoft application root
  // 'Microsoft Root Certificate Authority 2011'", which is the root
  // Microsoft's package chains to (measured on Windows 11 ARM64, both
  // packages: without the flag they fail, with it they pass). The flag
  // that would also accept Microsoft's test roots is never set.
  CERT_CHAIN_POLICY_MICROSOFT_ROOT = 7;
  MicrosoftApplicationRoot = $00020000;
  CERT_NAME_SIMPLE_DISPLAY_TYPE = 4;
  // Compared exactly, as transgui's script compares it (transgui's
  // vcredist_authenticode.iss at f592bfc9, L205-210). No issuer is pinned:
  // a shipped Setup cannot follow Microsoft's renewals.
  MicrosoftSigner = 'Microsoft Corporation';
  // The start of the package's ProductName. The rest differs between the
  // two packages of one release ("2022" in one, "v14" in the other, both
  // 14.52.37029.0, measured 2026-12-08), so only " Redistributable (" with
  // the architecture is matched besides.
  ProductNamePrefix = 'Microsoft Visual C++ ';
  TrustedInstallerSid = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464';
  SE_FILE_OBJECT = 1;
  OWNER_SECURITY_INFORMATION = 1;
  DACL_SECURITY_INFORMATION = 4;
  SDDL_REVISION_1 = 1;
  INVALID_FILE_ATTRIBUTES = $FFFFFFFF;
  ReparsePointAttribute = $400;
  DirectoryAttribute = $10;
  // The host's file name in the installation (package.ps1 stages it so).
  HostFile = 'garim-app.exe';
  GENERIC_WRITE = $40000000;
  // FILE_SHARE_READ, FILE_SHARE_WRITE and FILE_SHARE_DELETE.
  ShareEverything = 7;
  OPEN_EXISTING = 3;
  INVALID_HANDLE_VALUE = $FFFFFFFF;
  ERROR_SHARING_VIOLATION = 32;
  ERROR_MORE_DATA = 234;
  // One RM_PROCESS_INFO record (668 bytes) in a String's two-byte
  // characters.
  RecordChars = 334;
  RmService = 3;
  RmCritical = 1000;
  // RM_INVALID_TS_SESSION: Restart Manager could not tell the session.
  UnknownSession = $FFFFFFFF;
  // Inno Setup's own copy tries a held file once and retries four times,
  // a second apart (at tag is-6_7_1, Setup.Install.pas L1170 and
  // L505-528).
  ProbeRounds = 5;
  ShownNames = 3;
  // PROCESS_QUERY_LIMITED_INFORMATION: enough to read a process's image
  // path, and granted for more processes than a fuller right.
  ProcessQueryLimitedInformation = $1000;
  // The update mode (UpdateMode): the two switches Garim passes, the form
  // of its event's name (the prefix, then that many lowercase hexadecimal
  // digits; ADR-0010) and the argument Garim is started with again.
  UpdateEventSwitch = 'GARIMUPDATE';
  UpdateHostSwitch = 'GARIMHOST';
  UpdateEventPrefix = 'Local\me.netwalk.garim.update-';
  UpdateEventDigits = 32;
  UpdateOutcomeArgument = '--update-outcome=';
  // HolderSentence's log value for a holder that is Garim itself, which
  // the update mode's last probe compares (UpdateHeldByGarim).
  HolderGarim = 'garim';
  // How long Garim is given to end once asked: Mozilla's updater waits as
  // long for its parent (PARENT_WAIT, updater.cpp L88-91 at 916acd6c), and
  // Restart Manager's shutdown allows a program as much before it forces
  // it (Microsoft's page of that function).
  HostExitBoundMs = 30000;
  // SYNCHRONIZE, EVENT_MODIFY_STATE, WAIT_OBJECT_0, ERROR_INVALID_PARAMETER.
  ProcessSynchronize = $00100000;
  EventModifyState = $0002;
  WaitObject0 = 0;
  ErrorInvalidParameter = 87;

type
  // One program Restart Manager lists as holding a file, as
  // RecordsFromBuffer reads it.
  THolder = record
    Name: String;
    AppType, Status, Session, Restartable, ProcessId: Cardinal;
  end;
  THolders = array of THolder;
  // Windows' structures as this 32-bit program passes them: every field
  // four bytes. A record given as a var parameter to an external function
  // arrives as a pointer to its fields laid end to end (Pascal Script at
  // the commit Inno Setup 6.7.1 builds with, remobjects/pascalscript
  // d6e25439: Source/uPSRuntime.pas L2552-2563 places each field at the
  // sum of the sizes before it; Source/x86.inc L323-334 passes a var
  // record's data pointer), as transgui's script passes its own for the
  // same calls.
  TGuidValue = record
    Part1, Part2, Part3, Part4: Cardinal;
  end;
  TWintrustFileInfo = record
    StructSize, FilePath, FileHandle, KnownSubject: Cardinal;
  end;
  // WINTRUST_DATA with pSignatureSettings: 52 bytes.
  TWintrustData = record
    StructSize, PolicyCallbackData, SIPClientData, UIChoice, RevocationChecks, UnionChoice,
      FileInfo, StateAction, StateData, URLReference, ProviderFlags, UIContext, SignatureSettings: Cardinal;
  end;
  TChainPolicyPara = record
    StructSize, Flags, ExtraPolicyPara: Cardinal;
  end;
  TChainPolicyStatus = record
    StructSize, Error, ChainIndex, ElementIndex, ExtraPolicyStatus: Cardinal;
  end;
  // BY_HANDLE_FILE_INFORMATION.
  TFileInformation = record
    Attributes, CreatedLow, CreatedHigh, AccessedLow, AccessedHigh, WrittenLow, WrittenHigh,
      VolumeSerial, SizeHigh, SizeLow, Links, IndexHigh, IndexLow: Cardinal;
  end;

var
  // This run's refusal token, for the Preparing page; '' on every other page.
  RefusalToken: String;
  UninstallKeyAtStart: Boolean;
  CopyStarted: Boolean;
  RuntimeAddressEdit: TNewEdit;
  // The page that says what Setup does, made in every run with a window;
  // nil in a silent run.
  DoesPage: TWizardPage;
  // The runtime page and its button, made only in a run with a window
  // whose first refusal would be runtime-missing; nil otherwise.
  RuntimePage: TWizardPage;
  DownloadPage: TDownloadWizardPage;
  RuntimeButton: TNewButton;
  RuntimeStatusLabel: TNewStaticText;
  // The page's state, applied to its controls by ApplyRuntimePageState.
  // RuntimeBusy holds from the press until the press has ended.
  RuntimeBusy, RuntimeButtonEnabled: Boolean;
  RuntimeStatus: String;
  // The run directory this Setup made, '' when there is none, and whether
  // the copy in it passed every test of the rule.
  RunDir: String;
  RunCopyVerified: Boolean;
  // A removal of RunDir has failed and none has succeeded since, so the
  // log says when one does.
  RunDirRemovalFailed: Boolean;
  // The update mode: Garim's event was set (AskHostToClose), so Garim is
  // started again at the end; the last probe refused after that; the
  // install step completed (ssPostInstall). RefusalToken cannot tell the
  // end of the run the second: it is cleared when the page changes.
  // UpdateHeldByGarim: the last probe's holder was Garim itself
  // (HolderSentence's log value).
  UpdateAsked, UpdateLastProbeHeld, UpdateHeldByGarim, InstallDone: Boolean;

// Setup is a 32-bit program, so pointers are Cardinal.
function GetNamedSecurityInfoW(ObjectName: String; ObjectType: Integer; SecurityInfo: Cardinal;
  var Owner, Group, Dacl, Sacl, Descriptor: Cardinal): Cardinal;
  external 'GetNamedSecurityInfoW@advapi32.dll stdcall';
function ConvertSecurityDescriptorToStringSecurityDescriptorW(Descriptor: Cardinal;
  Revision: Cardinal; SecurityInfo: Cardinal; var Text: Cardinal; var TextLength: Cardinal): Boolean;
  external 'ConvertSecurityDescriptorToStringSecurityDescriptorW@advapi32.dll stdcall';
function LocalFree(Memory: Cardinal): Cardinal;
  external 'LocalFree@kernel32.dll stdcall';
function lstrlenW(Text: Cardinal): Integer;
  external 'lstrlenW@kernel32.dll stdcall';
procedure RtlMoveMemory(Destination: String; Source: Cardinal; Count: Cardinal);
  external 'RtlMoveMemory@kernel32.dll stdcall';
function GetFileAttributesW(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';
function CreateFileW(Name: String; Access, Share, Security, Disposition, Flags, Template: Cardinal): Cardinal;
  external 'CreateFileW@kernel32.dll stdcall';
function CloseHandle(Handle: Cardinal): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';
function GetCurrentProcessId: Cardinal;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function ProcessIdToSessionId(ProcessId: Cardinal; var SessionId: Cardinal): Boolean;
  external 'ProcessIdToSessionId@kernel32.dll stdcall';
function OpenProcess(Access, Inherit, ProcessId: Cardinal): Cardinal;
  external 'OpenProcess@kernel32.dll stdcall';
function QueryFullProcessImageNameW(Process, Flags: Cardinal; Name: String; var Size: Cardinal): Boolean;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
// The update mode's event and the wait for Garim's end.
function OpenEventW(Access, Inherit: Cardinal; Name: String): Cardinal;
  external 'OpenEventW@kernel32.dll stdcall';
function SetEvent(Event: Cardinal): Boolean;
  external 'SetEvent@kernel32.dll stdcall';
function WaitForSingleObject(Handle, Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
// Restart Manager, delay-loaded so that Setup and the uninstaller start
// without it: a call then raises an exception, which ReadHolders catches.
// A String passed by value hands over its characters, which the callee
// may write into (as RtlMoveMemory above); FileName is the one pointer of
// the array of file names.
function RmStartSession(var Session: Cardinal; Flags: Cardinal; Key: String): Cardinal;
  external 'RmStartSession@rstrtmgr.dll stdcall delayload';
function RmRegisterResources(Session, FileCount: Cardinal; var FileName: Cardinal;
  AppCount, Apps, ServiceCount, Services: Cardinal): Cardinal;
  external 'RmRegisterResources@rstrtmgr.dll stdcall delayload';
function RmGetList(Session: Cardinal; var Needed, Count: Cardinal; Buffer: String;
  var Reasons: Cardinal): Cardinal;
  external 'RmGetList@rstrtmgr.dll stdcall delayload';
function RmEndSession(Session: Cardinal): Cardinal;
  external 'RmEndSession@rstrtmgr.dll stdcall delayload';
// For Microsoft's runtime package. Inno Setup loads these DLLs from
// System32 only (Components/SafeDLLPath.pas L50-52 at tag is-6_7_1:
// SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)).
function CreateDirectoryW(Path: String; Security: Cardinal): Boolean;
  external 'CreateDirectoryW@kernel32.dll stdcall';
function GetFileType(Handle: Cardinal): Cardinal;
  external 'GetFileType@kernel32.dll stdcall';
function GetFileInformationByHandle(Handle: Cardinal; var Information: TFileInformation): Boolean;
  external 'GetFileInformationByHandle@kernel32.dll stdcall';
function GetFinalPathNameByHandleW(Handle: Cardinal; Path: String; Chars, Flags: Cardinal): Cardinal;
  external 'GetFinalPathNameByHandleW@kernel32.dll stdcall';
function GetLongPathNameW(ShortPath: String; LongPath: String; Chars: Cardinal): Cardinal;
  external 'GetLongPathNameW@kernel32.dll stdcall';
function ReadFile(Handle: Cardinal; Buffer: String; Wanted: Cardinal; var Done: Cardinal; Overlapped: Cardinal): Boolean;
  external 'ReadFile@kernel32.dll stdcall';
function WriteFile(Handle: Cardinal; Buffer: String; Wanted: Cardinal; var Done: Cardinal; Overlapped: Cardinal): Boolean;
  external 'WriteFile@kernel32.dll stdcall';
function GlobalAlloc(Flags, Bytes: Cardinal): Cardinal;
  external 'GlobalAlloc@kernel32.dll stdcall';
function GlobalFree(Memory: Cardinal): Cardinal;
  external 'GlobalFree@kernel32.dll stdcall';
function CopyPathInto(Destination: Cardinal; const Source: String; Chars: Integer): Cardinal;
  external 'lstrcpynW@kernel32.dll stdcall';
procedure StoreFileInfo(Destination: Cardinal; var Source: TWintrustFileInfo; Count: Cardinal);
  external 'RtlMoveMemory@kernel32.dll stdcall';
procedure ReadCardinal(var Destination: Cardinal; Source: Cardinal; Count: Cardinal);
  external 'RtlMoveMemory@kernel32.dll stdcall';
function WinVerifyTrust(Window: Cardinal; var Action: TGuidValue; var Data: TWintrustData): Integer;
  external 'WinVerifyTrust@wintrust.dll stdcall';
function WTHelperProvDataFromStateData(State: Cardinal): Cardinal;
  external 'WTHelperProvDataFromStateData@wintrust.dll stdcall';
function WTHelperGetProvSignerFromChain(ProviderData, SignerIndex, CounterSigner, CounterSignerIndex: Cardinal): Cardinal;
  external 'WTHelperGetProvSignerFromChain@wintrust.dll stdcall';
function WTHelperGetProvCertFromChain(Signer, CertIndex: Cardinal): Cardinal;
  external 'WTHelperGetProvCertFromChain@wintrust.dll stdcall';
function CertVerifyCertificateChainPolicy(Policy, Chain: Cardinal; var Para: TChainPolicyPara;
  var Status: TChainPolicyStatus): Boolean;
  external 'CertVerifyCertificateChainPolicy@crypt32.dll stdcall';
function CertGetNameStringW(Certificate, NameType, Flags, TypePara: Cardinal; Name: String; Chars: Cardinal): Cardinal;
  external 'CertGetNameStringW@crypt32.dll stdcall';
function GetFileVersionInfoSizeW(Path: String; var Ignored: Cardinal): Cardinal;
  external 'GetFileVersionInfoSizeW@version.dll stdcall';
function GetFileVersionInfoW(Path: String; Ignored, Bytes: Cardinal; Block: String): Boolean;
  external 'GetFileVersionInfoW@version.dll stdcall';
function VerQueryValueW(Block: String; SubBlock: String; var Value: Cardinal; var ValueChars: Cardinal): Boolean;
  external 'VerQueryValueW@version.dll stdcall';
#ifdef TestHooks
procedure CopyBytes(Destination: String; Source: AnsiString; Count: Cardinal);
  external 'RtlMoveMemory@kernel32.dll stdcall';
#endif

function FixedDir: String;
begin
  Result := ExpandConstant('{commonpf64}\Garim');
end;

// Whether S is a class id in its registry form: 38 characters, braces
// around 8-4-4-4-12 hexadecimal digits of either case with hyphens
// between. Anything else, an empty text above all, would turn a key
// of Garim Camera's into its parent.
function IsClassId(const S: String): Boolean;
var
  I: Integer;
  C: Char;
begin
  Result := Length(S) = 38;
  if not Result then
    Exit;
  for I := 1 to 38 do begin
    C := S[I];
    case I of
      1: Result := Result and (C = '{');
      38: Result := Result and (C = '}');
      10, 15, 20, 25: Result := Result and (C = '-');
    else
      Result := Result and (((C >= '0') and (C <= '9')) or ((C >= 'a') and (C <= 'f')) or ((C >= 'A') and (C <= 'F')));
    end;
  end;
end;

// The class id the keys are named by: the script's own. Test builds
// only: the value ClassIdIs stands in for it, and only when it is no
// class id, so a test build removes nothing by it and no value there
// can choose a real key (another class, or the video input category)
// for the removal.
function CameraClassId: String;
#ifdef TestHooks
var
  StandIn: String;
#endif
begin
  Result := ClassId;
#ifdef TestHooks
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'ClassIdIs', StandIn) and not IsClassId(StandIn) then
    Result := StandIn;
#endif
end;

function ClassKey: String;
begin
  Result := ClassKeyPrefix + CameraClassId;
end;

function CategoryEntry: String;
begin
  Result := CategoryEntryPrefix + CameraClassId;
end;

// Removes Garim Camera's class key and category entry from one
// registry view. The only place that deletes a registry key. It
// deletes nothing unless the class id has its form: Inno Setup
// guards its own [Registry] delete flags against a blank subkey
// ("To prevent disasters", its help; IsDeletableSubkey in
// Setup.Install.pas at tag is-6_7_1), and the function a script
// calls refuses only an empty name; Microsoft's DirectShow base
// classes refuse an empty subkey the same way (dllsetup.cpp,
// EliminateSubKey).
procedure DeleteCameraKeys(RootKey: Integer);
var
  Id: String;
begin
  Id := CameraClassId;
  if not IsClassId(Id) then begin
    Log('garim: the class id is not one; no registry key is removed');
    Exit;
  end;
  RegDeleteKeyIncludingSubkeys(RootKey, ClassKeyPrefix + Id);
  RegDeleteKeyIncludingSubkeys(RootKey, CategoryEntryPrefix + Id);
end;

// Removes Garim Camera's class key and category entry from both registry
// views, whatever wrote them.
procedure RemoveCameraKeys;
begin
  DeleteCameraKeys(HKLM32);
  DeleteCameraKeys(HKLM64);
end;

// --- The directory's access rules ---

// Path's owner and DACL as SDDL text; returns 0 or the error code.
function SecurityDescriptorText(const Path: String; var Text: String): Cardinal;
var
  Owner, Group, Dacl, Sacl, Descriptor, TextPointer, TextLength: Cardinal;
  Chars: Integer;
begin
  Text := '';
  Result := GetNamedSecurityInfoW(Path, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION or DACL_SECURITY_INFORMATION,
    Owner, Group, Dacl, Sacl, Descriptor);
  if Result <> 0 then
    Exit;
  try
    if not ConvertSecurityDescriptorToStringSecurityDescriptorW(Descriptor, SDDL_REVISION_1,
      OWNER_SECURITY_INFORMATION or DACL_SECURITY_INFORMATION, TextPointer, TextLength) then begin
      Result := DLLGetLastError;
      if Result = 0 then
        Result := $FFFFFFFF;
      Exit;
    end;
    try
      Chars := lstrlenW(TextPointer);
      SetLength(Text, Chars);
      if Chars > 0 then
        RtlMoveMemory(Text, TextPointer, Chars * 2);
    finally
      LocalFree(TextPointer);
    end;
  finally
    LocalFree(Descriptor);
  end;
end;

// Whether an ACE's flags (pairs of letters: OI, CI, NP, IO, ID, SA, FA)
// hold the pair Flag.
function HasAceFlag(const Flags, Flag: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  if Length(Flags) mod 2 <> 0 then
    Exit;
  I := 1;
  while I < Length(Flags) do begin
    if Copy(Flags, I, 2) = Flag then begin
      Result := True;
      Exit;
    end;
    I := I + 2;
  end;
end;

// Field Index of an ACE's text, its fields separated by ';': 0 the type,
// 1 the flags, 2 the rights, 5 the trustee; '' when there is no such field.
function AceField(Ace: String; Index: Integer): String;
var
  I, Separator: Integer;
begin
  Result := '';
  for I := 1 to Index do begin
    Separator := Pos(';', Ace);
    if Separator = 0 then
      Exit;
    Delete(Ace, 1, Separator);
  end;
  Separator := Pos(';', Ace);
  if Separator = 0 then
    Result := Ace
  else
    Result := Copy(Ace, 1, Separator - 1);
end;

// The rights a trustee other than Administrators, SYSTEM, TrustedInstaller
// (and CREATOR OWNER on an inherit-only entry) may hold: read and execute.
// Windows writes them on a child of Program Files as 0x1200a9 (the
// directory itself) and GXGR (inherit-only, for what is made inside);
// the generic and the file letters are also accepted alone or in the other
// order: GXGR, GRGX, FRFX, FXFR, GR, GX, FR, FX. Anything else (FA, GA, GW,
// FW, 0x1301bf or any other number, WD, WO, SD, DC, ...) can change the
// directory or what is in it.
function IsReadAndExecute(const Rights: String): Boolean;
begin
  Result := (Lowercase(Rights) = '0x1200a9') or (Rights = 'GXGR') or (Rights = 'GRGX') or
    (Rights = 'FRFX') or (Rights = 'FXFR') or (Rights = 'GR') or (Rights = 'GX') or
    (Rights = 'FR') or (Rights = 'FX');
end;

// A trustee as the log may name it: a two-letter well-known alias (BU, WD,
// AU, ...), never a full SID, which could be a user's.
function TrusteeName(const Trustee: String): String;
begin
  if Length(Trustee) = 2 then
    Result := Trustee
  else
    Result := 'another account';
end;

// Why one ACE (the text inside its parentheses) is not acceptable, or ''.
// A DACL's ACE types in SDDL (Microsoft, "ACE strings"): A, OA, XA, ZA
// (allow: plain, object, callback, callback object) and D, OD, XD (deny).
// A deny entry is always acceptable. A callback allow entry is refused
// even when inherited: its condition is not read, and a child of Program
// Files carries none. Every other entry, of a type known or not, must be
// inherited when Inheritance is set, and may grant only read and execute
// to anyone but Administrators, SYSTEM, TrustedInstaller and CREATOR OWNER
// on an inherit-only entry.
function AceProblem(const Ace: String; Inheritance: Boolean): String;
var
  AceType, Flags, Trustee: String;
begin
  Result := '';
  AceType := AceField(Ace, 0);
  Flags := AceField(Ace, 1);
  Trustee := AceField(Ace, 5);
  if Trustee = '' then begin
    Result := 'an entry cannot be read';
    Exit;
  end;
  if (AceType = 'D') or (AceType = 'OD') or (AceType = 'XD') then
    Exit;
  if (AceType = 'XA') or (AceType = 'ZA') then begin
    Result := 'a conditional allow entry (type ' + AceType + ')';
    Exit;
  end;
  if Inheritance and not HasAceFlag(Flags, 'ID') then begin
    Result := 'an entry of type ' + AceType + ' is not inherited';
    Exit;
  end;
  if (Trustee = 'BA') or (Trustee = 'SY') or (Trustee = TrustedInstallerSid) then
    Exit;
  if (Trustee = 'CO') and HasAceFlag(Flags, 'IO') then
    Exit;
  if not IsReadAndExecute(AceField(Ace, 2)) then
    Result := 'an entry grants ' + TrusteeName(Trustee) + ' more than read and execute';
end;

// Why the DACL part of an SDDL text (from DaclAt, the position of D:) is
// not acceptable, or ''. In this order: the DACL's flags (the text between
// D: and the first entry) must not be NO_ACCESS_CONTROL (no DACL: everyone
// may do anything), nor, with Inheritance (Garim's directories), hold P
// (protected); without Inheritance (Program Files, whose DACL is
// protected) only the rights are read. Then no double quote (a
// condition's string, which could hold parentheses; conditions are not
// read). Then each entry (AceProblem), found by its parentheses, counting
// nested ones (a condition holds some); then the parentheses must balance
// and there must be at least one entry. The flags come first so that a
// protected DACL is reported as protected, whatever its entries.
function DaclProblem(const Sddl: String; DaclAt: Integer; Inheritance: Boolean): String;
var
  I, Depth, Start, Entries: Integer;
  Flags: String;
begin
  Result := '';
  Flags := Copy(Sddl, DaclAt + 2, Length(Sddl));
  if Pos('(', Flags) > 0 then
    Flags := Copy(Flags, 1, Pos('(', Flags) - 1);
  if Pos('NO_ACCESS_CONTROL', Flags) > 0 then begin
    Result := 'there is no DACL, so everyone has full access';
    Exit;
  end;
  if Inheritance and (Pos('P', Flags) > 0) then begin
    Result := 'the DACL is protected';
    Exit;
  end;
  if Pos('"', Copy(Sddl, DaclAt, Length(Sddl))) > 0 then begin
    Result := 'a conditional entry holds a string';
    Exit;
  end;
  Entries := 0;
  Depth := 0;
  Start := 0;
  I := DaclAt + 2;
  while I <= Length(Sddl) do begin
    if Sddl[I] = '(' then begin
      if Depth = 0 then
        Start := I + 1;
      Depth := Depth + 1;
    end else if Sddl[I] = ')' then begin
      Depth := Depth - 1;
      if Depth < 0 then begin
        Result := 'the DACL cannot be read';
        Exit;
      end;
      if Depth = 0 then begin
        Entries := Entries + 1;
        Result := AceProblem(Copy(Sddl, Start, I - Start), Inheritance);
        if Result <> '' then
          Exit;
      end;
    end;
    I := I + 1;
  end;
  if Depth <> 0 then
    Result := 'the DACL cannot be read'
  else if Entries = 0 then
    // Nobody could write it; it is not how a directory under Program
    // Files is made, and the copy would fail later with a vaguer error.
    Result := 'the DACL has no entries';
end;

// Why an SDDL text with owner and DACL is not one only an administrator
// could have made, or '': the owner must be Administrators, SYSTEM or
// TrustedInstaller, and DaclProblem with the inheritance rule. A directory
// made the ordinary way under Program Files, or left by a killed Setup,
// passes. scripts\check_install.ps1's Get-AclProblem applies the same rule.
// Why the owner of an SDDL text with owner and DACL (and no group, as
// SecurityDescriptorText reads it) is not Administrators, SYSTEM or
// TrustedInstaller, or ''; any other owner could rewrite the DACL. Sets
// DaclAt to the position of D:.
function OwnerProblem(const Sddl: String; var DaclAt: Integer): String;
var
  Owner: String;
begin
  Result := '';
  if Copy(Sddl, 1, 2) <> 'O:' then begin
    Result := 'no owner in the security descriptor';
    Exit;
  end;
  DaclAt := Pos('D:', Sddl);
  if DaclAt = 0 then begin
    Result := 'no DACL part in the security descriptor';
    Exit;
  end;
  Owner := Copy(Sddl, 3, DaclAt - 3);
  if (Owner <> 'BA') and (Owner <> 'SY') and (Owner <> TrustedInstallerSid) then
    Result := 'the owner is not Administrators, SYSTEM or TrustedInstaller';
end;

function AclProblem(const Sddl: String): String;
var
  DaclAt: Integer;
begin
  Result := OwnerProblem(Sddl, DaclAt);
  if Result = '' then
    Result := DaclProblem(Sddl, DaclAt, True);
end;

// The Program Files directory whose rules the check reads.
function ProgramFilesDir: String;
#ifdef TestHooks
var
  Hooked: String;
#endif
begin
  Result := ExpandConstant('{commonpf64}');
#ifdef TestHooks
  // Test builds only: the tests point the check at a directory they made,
  // so that the machine's own Program Files is never changed.
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'ProgramFilesPath', Hooked) then
    Result := Hooked;
#endif
end;

// Program Files itself: what it grants is what every directory made in it
// inherits, so a grant beyond read and execute there would let the first
// install succeed and refuse every later one. Refused from the first. Its
// owner is held to the same rule as Garim's directories (an owner can
// rewrite the DACL); its DACL is protected and its entries are its own, so
// only what they grant is read.
function ProgramFilesProblem: String;
var
  Sddl: String;
  Error: Cardinal;
  DaclAt: Integer;
begin
  Error := SecurityDescriptorText(ProgramFilesDir, Sddl);
  if Error <> 0 then
    Result := 'the security descriptor could not be read, error ' + IntToStr(Error)
  else begin
    Result := OwnerProblem(Sddl, DaclAt);
    if Result = '' then
      Result := DaclProblem(Sddl, DaclAt, False);
  end;
  if Result <> '' then
    Result := 'Program Files: ' + Result;
end;

// '' when Path does not exist, or is a directory, not a reparse point,
// that passes AclProblem; else what is wrong. Name stands for the path in
// the log, which names no path.
function DirectoryProblem(const Path, Name: String): String;
var
  Sddl: String;
  Error, Attributes: Cardinal;
begin
  Result := '';
  Attributes := GetFileAttributesW(Path);
  if Attributes = INVALID_FILE_ATTRIBUTES then
    Exit;
  // A junction or a link would put Garim's files where its target is.
  if (Attributes and ReparsePointAttribute) <> 0 then begin
    Result := Name + ': a reparse point (a junction or a link)';
    Exit;
  end;
  if (Attributes and DirectoryAttribute) = 0 then
    Exit;
  Error := SecurityDescriptorText(Path, Sddl);
  if Error <> 0 then
    Result := Name + ': the security descriptor could not be read, error ' + IntToStr(Error)
  else begin
    Result := AclProblem(Sddl);
    if Result <> '' then
      Result := Name + ': ' + Result;
  end;
end;

// DirectoryProblem for Path and every directory under it. The existing tree
// is walked rather than the stage's list of directories, so nothing can
// drift between the two and a directory Setup would not touch is checked
// too. A reparse point is refused before anything below it is read.
function TreeProblem(const Path, Name: String): String;
var
  FindRec: TFindRec;
begin
  Result := DirectoryProblem(Path, Name);
  if (Result <> '') or not DirExists(Path) then
    Exit;
  // A directory that cannot be listed hides what is below it.
  if not FindFirst(Path + '\*', FindRec) then begin
    Result := Name + ': it cannot be listed';
    Exit;
  end;
  try
    repeat
      if ((FindRec.Attributes and DirectoryAttribute) <> 0) and (FindRec.Name <> '.') and
         (FindRec.Name <> '..') then begin
        // Listed, so it exists: attributes that cannot be read (a name
        // ending in a dot or a space, made with a \\?\ path; a path longer
        // than Setup, which does not declare itself long-path aware, can
        // open) hide it from the check, so it is refused, not skipped.
        if GetFileAttributesW(Path + '\' + FindRec.Name) = INVALID_FILE_ATTRIBUTES then begin
          Result := 'a directory under Garim: its attributes cannot be read';
          Exit;
        end;
        Result := TreeProblem(Path + '\' + FindRec.Name, 'a directory under Garim');
        if Result <> '' then
          Exit;
      end;
    until not FindNext(FindRec);
  finally
    FindClose(FindRec);
  end;
end;

// --- The Microsoft C++ runtime ---

function RuntimeKey: String;
#ifdef TestHooks
var
  Prefix: String;
#endif
begin
  Result := RuntimeKeyPrefix;
#ifdef TestHooks
  // Test builds only: the tests plant values under a prefix of their own.
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'RuntimeKeyPrefix', Prefix) then
    Result := Prefix;
#endif
  Result := Result + '\' + RuntimeArch;
end;

// Whether one registry view, alone, holds Major and Minor as DWORDs at
// least the required version (major first). Installed is not read:
// Microsoft does not document it. Found says what the view holds.
function RuntimeQualifies(RootKey: Integer; const Key: String; var Found: String): Boolean;
var
  Major, Minor: Cardinal;
begin
  Result := False;
  if not RegQueryDWordValue(RootKey, Key, 'Major', Major) then begin
    Found := 'none';
    Exit;
  end;
  if not RegQueryDWordValue(RootKey, Key, 'Minor', Minor) then begin
    Found := IntToStr(Major) + ' without a minor';
    Exit;
  end;
  Found := IntToStr(Major) + '.' + IntToStr(Minor);
  Result := (Major > RuntimeMinMajor) or ((Major = RuntimeMinMajor) and (Minor >= RuntimeMinMinor));
end;

// --- Versions ---

function WithoutTestSuffix(const Version: String): String;
begin
  Result := Version;
  if (Length(Result) > 5) and (Copy(Result, Length(Result) - 4, 5) = '-test') then
    SetLength(Result, Length(Result) - 5);
end;

// The next dot-separated number of Rest, removed from it.
function NextVersionPart(var Rest: String): Integer;
var
  Dot: Integer;
begin
  Dot := Pos('.', Rest);
  if Dot = 0 then begin
    Result := StrToIntDef(Rest, 0);
    Rest := '';
  end else begin
    Result := StrToIntDef(Copy(Rest, 1, Dot - 1), 0);
    Delete(Rest, 1, Dot);
  end;
end;

// Whether version A is higher than B, comparing numbers (0.10.0 > 0.9.0).
function VersionIsHigher(A, B: String): Boolean;
var
  X, Y: Integer;
begin
  Result := False;
  A := WithoutTestSuffix(A);
  B := WithoutTestSuffix(B);
  while (A <> '') or (B <> '') do begin
    X := NextVersionPart(A);
    Y := NextVersionPart(B);
    if X <> Y then begin
      Result := X > Y;
      Exit;
    end;
  end;
end;

// --- Programs that hold Garim's files ---

// The directory this run replaces files in or removes: the fixed one for
// Setup (Refusal has refused any other before it asks), the uninstaller's
// own {app}.
function GuardedDir: String;
begin
  if IsUninstaller then
    Result := ExpandConstant('{app}')
  else
    Result := FixedDir;
end;

// The files whose holder must let go first: 0 the host, 1 the x86 filter,
// 2 the native filter; '' beyond.
function GuardedFile(Index: Integer): String;
begin
  case Index of
    0: Result := GuardedDir + '\' + HostFile;
    1: Result := GuardedDir + '\filters\garim-camera-x86.dll';
    2: Result := GuardedDir + '\filters\' + NativeFilter;
  else
    Result := '';
  end;
end;

// Whether Path exists and a running program holds it. The probe is
// Chromium's installer's (chrome/installer/util/conditional_work_item.cc
// L57-85 at 5478b1c4, ConditionFileInUse): an open for write that shares
// everything, so only a handle that refuses write sharing, or a mapped
// image, makes it fail with a sharing violation (Microsoft's FAT sample,
// filesys/fastfat/create.c L3573-3592 at bc620750, refuses a write open
// of a file mapped as an image). OPEN_EXISTING, nothing written; the
// handle is closed at once. Only error 32 counts: a file that cannot be
// opened for another reason is left to the copy's own error handling.
function IsHeld(const Path: String): Boolean;
var
  Handle: Cardinal;
begin
  Result := False;
  if not FileExists(Path) then
    Exit;
  Handle := CreateFileW(Path, GENERIC_WRITE, ShareEverything, 0, OPEN_EXISTING, 0, 0);
  if Handle <> INVALID_HANDLE_VALUE then
    CloseHandle(Handle)
  else
    Result := DLLGetLastError = ERROR_SHARING_VIOLATION;
end;

// Whether any guarded file from First (GuardedFile's numbers: 0 all three,
// 1 the two filters) stays held over the rounds Inno Setup's own copy
// would wait, each probed each round: a reader that shares no write access
// and lets go within them is waited out, a loaded image is not. The page
// does not repaint while it waits (a script cannot process messages),
// about four seconds at most.
function AnyHeld(First: Integer): Boolean;
var
  Attempt, I: Integer;
begin
  Result := False;
  for Attempt := 1 to ProbeRounds do begin
    Result := False;
    for I := First to 2 do
      if IsHeld(GuardedFile(I)) then
        Result := True;
#ifdef TestHooks
    if Result then
      Log('garim-test-probe: round ' + IntToStr(Attempt) + ' held')
    else
      Log('garim-test-probe: round ' + IntToStr(Attempt) + ' free');
#endif
    if not Result then
      Exit;
    if Attempt < ProbeRounds then
      Sleep(1000);
  end;
end;

// The 32-bit little-endian value in Buffer's characters CharIndex and
// CharIndex + 1 (1-based).
function DWordAt(const Buffer: String; CharIndex: Integer): Cardinal;
var
  LowPart, HighPart: Cardinal;
begin
  LowPart := Ord(Buffer[CharIndex]);
  HighPart := Ord(Buffer[CharIndex + 1]);
  Result := LowPart or (HighPart shl 16);
end;

// The one reader of Restart Manager's RM_PROCESS_INFO records (Microsoft's
// restartmanager.h; Inno Setup's Components/RestartManager.pas L60-76 at
// tag is-6_7_1): per record of 668 bytes, the process id at byte 0, the
// name at 12 (256 characters, ended by #0), the application type at 652,
// the status at 656, the session at 660, restartable at 664. False, and
// no holders, when Buffer is shorter than Count records.
function RecordsFromBuffer(const Buffer: String; Count: Integer; var Holders: THolders): Boolean;
var
  I, Start, NameEnd: Integer;
  Holder: THolder;
begin
  SetArrayLength(Holders, 0);
  Result := (Count >= 0) and (Length(Buffer) >= Count * RecordChars);
  if not Result then
    Exit;
  SetArrayLength(Holders, Count);
  for I := 0 to Count - 1 do begin
    Start := I * RecordChars + 1;
    Holder.ProcessId := DWordAt(Buffer, Start);
    Holder.Name := Copy(Buffer, Start + 6, 256);
    NameEnd := Pos(#0, Holder.Name);
    if NameEnd > 0 then
      Holder.Name := Copy(Holder.Name, 1, NameEnd - 1);
    Holder.AppType := DWordAt(Buffer, Start + 326);
    Holder.Status := DWordAt(Buffer, Start + 328);
    Holder.Session := DWordAt(Buffer, Start + 330);
    Holder.Restartable := DWordAt(Buffer, Start + 332);
    Holders[I] := Holder;
  end;
end;

#ifdef TestHooks
// Test builds only: the tests stand in for what Restart Manager reports.
// HoldersFail (1) makes the read fail; HolderRecords holds raw records,
// copied byte for byte into the String the real list arrives in and read
// by the same parser. True when a hook decided; Found is then the read's
// result.
function HookedHolders(var Holders: THolders; var Found: Boolean): Boolean;
var
  Fail: Cardinal;
  Bytes: AnsiString;
  Buffer: String;
begin
  Result := True;
  Found := False;
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'HoldersFail', Fail) and (Fail = 1) then
    Exit;
  if not RegQueryBinaryValue(HKLM64, 'SOFTWARE\GarimTest', 'HolderRecords', Bytes) then begin
    Result := False;
    Exit;
  end;
  if Length(Bytes) mod (RecordChars * 2) <> 0 then
    Exit;
  SetLength(Buffer, Length(Bytes) div 2);
  if Length(Bytes) > 0 then
    CopyBytes(Buffer, Bytes, Length(Bytes));
  Found := RecordsFromBuffer(Buffer, Length(Bytes) div (RecordChars * 2), Holders);
end;

// Test builds only: each record as numbers, so the tests can check the
// layout against holders whose process ids they know.
procedure LogRecords(var Holders: THolders);
var
  I: Integer;
begin
  for I := 0 to GetArrayLength(Holders) - 1 do
    Log('garim-test-record: pid=' + IntToStr(Holders[I].ProcessId) + ' type=' + IntToStr(Holders[I].AppType) +
      ' status=' + IntToStr(Holders[I].Status) + ' session=' + IntToStr(Holders[I].Session) +
      ' restartable=' + IntToStr(Holders[I].Restartable));
end;
#endif

// The holders of the guarded files in an open Restart Manager session:
// each existing file registered, then the list. False when a call fails
// or the list names nobody.
function ListHolders(Session: Cardinal; var Holders: THolders): Boolean;
var
  Needed, Count, Reasons, FilePointer, Error: Cardinal;
  Path, Buffer: String;
  I, Calls: Integer;
begin
  Result := False;
  for I := 0 to 2 do begin
    Path := GuardedFile(I);
    if FileExists(Path) then begin
      // A pointer to Path's characters; Path is not changed until the
      // call has returned.
      FilePointer := CastStringToInteger(Path);
      if RmRegisterResources(Session, 1, FilePointer, 0, 0, 0, 0) <> 0 then
        Exit;
    end;
  end;
  // With no room, the answer is ERROR_MORE_DATA and how many there are
  // when anyone holds a file; anything else names nobody.
  Count := 0;
  Buffer := '';
  if RmGetList(Session, Needed, Count, Buffer, Reasons) <> ERROR_MORE_DATA then
    Exit;
  // A program may start or end between calls: at most three more.
  Calls := 0;
  repeat
    Calls := Calls + 1;
    Count := Needed;
    SetLength(Buffer, Needed * RecordChars);
    Error := RmGetList(Session, Needed, Count, Buffer, Reasons);
  until (Error <> ERROR_MORE_DATA) or (Calls = 3);
  // Count is what this call filled; the rest of the buffer is not.
  if Error = 0 then
    Result := RecordsFromBuffer(Buffer, Count, Holders);
end;

// The programs Restart Manager lists as holding a guarded file (as Inno
// Setup reads them for its own close-applications step, which Garim does
// not use: Setup.WizardForm.pas L2012-2100 at tag is-6_7_1). False, with
// no holders, when the list cannot be read or names nobody. It only
// decides what the refusal says, never whether to refuse. No Exit stands
// inside the try..finally: the session is always ended.
function ReadHolders(var Holders: THolders): Boolean;
var
  Session: Cardinal;
  Key: String;
#ifdef TestHooks
  Found: Boolean;
#endif
begin
  Result := False;
  SetArrayLength(Holders, 0);
#ifdef TestHooks
  if HookedHolders(Holders, Found) then begin
    Result := Found;
    Exit;
  end;
#endif
  try
    // CCH_RM_SESSION_KEY + 1 characters, all #0: RmStartSession does not
    // always end the key (Setup.MainFunc.pas L3705-3709 at is-6_7_1).
    Key := StringOfChar(#0, 33);
    if RmStartSession(Session, 0, Key) = 0 then begin
      try
        Result := ListHolders(Session, Holders);
      finally
        RmEndSession(Session);
      end;
    end;
  except
    Result := False;
  end;
  if not Result then
    SetArrayLength(Holders, 0);
end;

// The session this process runs in, when it can be read and is one whose
// programs may be named: session 0 is not, since a run as SYSTEM or from
// a scheduled task is there beside other accounts' services and tasks.
// False makes every holder count as another session's, so nobody is
// named.
function OwnSession(var Session: Cardinal): Boolean;
#ifdef TestHooks
var
  Hooked: Cardinal;
#endif
begin
  Result := ProcessIdToSessionId(GetCurrentProcessId, Session);
#ifdef TestHooks
  // Test builds only: OwnSessionIs stands in for the session read,
  // SessionReadFails (1) for a failed read.
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'OwnSessionIs', Hooked) then begin
    Session := Hooked;
    Result := True;
  end;
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'SessionReadFails', Hooked) and (Hooked = 1) then
    Result := False;
  if Result then
    Log('garim-test-own-session: ' + IntToStr(Session));
#endif
  Result := Result and (Session <> 0);
end;

// Whether a character of a holder's name becomes a space: a control
// character (U+0000 to U+001F, U+007F to U+009F) or a line or paragraph
// separator (U+2028, U+2029), which could start a new log line; a mark
// that turns the direction of text (U+200E, U+200F, U+202A to U+202E,
// U+2066 to U+2069, U+061C), a zero-width character (U+200B to U+200D,
// U+2060) or U+FEFF, which could make a name read as other text; "/"
// and ":" (no path or token-like text survives); ";" (it separates names
// in the log); "%" (a message argument); "&" (a label's shortcut mark).
function IsReplacedInName(C: Char): Boolean;
var
  Code: Integer;
begin
  Code := Ord(C);
  Result := (Code < $20) or ((Code >= $7F) and (Code <= $9F)) or (Code = $2028) or (Code = $2029) or
    ((Code >= $200B) and (Code <= $200F)) or ((Code >= $202A) and (Code <= $202E)) or
    ((Code >= $2066) and (Code <= $2069)) or (Code = $061C) or (Code = $2060) or (Code = $FEFF) or
    (C = '/') or (C = ':') or (C = ';') or (C = '%') or (C = '&');
end;

// A holder's name as it may be shown and logged: another program's text,
// so never used as a path, a command or a format. Only what follows the
// last backslash; each character IsReplacedInName names becomes a space;
// at most 60 characters, trimmed. May be ''.
function CleanName(const Raw: String): String;
var
  I, Start: Integer;
begin
  Result := '';
  I := Length(Raw);
  while (I > 0) and (Raw[I] <> '\') do
    I := I - 1;
  Start := I + 1;
  for I := Start to Length(Raw) do
    if IsReplacedInName(Raw[I]) then
      Result := Result + ' '
    else
      Result := Result + Raw[I];
  Result := Trim(Copy(Result, 1, 60));
end;

// Whether the process behind Process (a handle with at least the limited
// query right) runs the installed host: the path Windows reports for it
// equals the installed host's, ASCII case ignored. False when the path
// cannot be read, as for a process that has ended. The one comparison,
// for a holder (HolderIsGarim) and for the update mode (AskHostToClose);
// the path is compared, never shown or logged.
function IsInstalledHost(Process: Cardinal): Boolean;
var
  Size: Cardinal;
  Buffer: String;
begin
  Result := False;
  Buffer := StringOfChar(#0, 1024);
  Size := 1024;
  if QueryFullProcessImageNameW(Process, 0, Buffer, Size) and (Size < 1024) then
    Result := CompareText(Copy(Buffer, 1, Size), GuardedDir + '\' + HostFile) = 0;
end;

// Whether Holder is Garim's host. Garim is recognised by where the
// holder's program file lies, not by the name Restart Manager reports:
// Windows documents that name only as "the user-friendly name for the
// application", and for a program with a version resource and a
// translated window title it can change with the program's description
// and language. Others compare the process's image path, read through a
// PROCESS_QUERY_LIMITED_INFORMATION handle, and leave out a process they
// cannot open: Microsoft's inno-updater (the updater VS Code runs beside
// its Inno Setup script), src/process.rs at 06b0d21b, the open and
// paths_equal (L176-180, L418-435); Chromium,
// chrome/installer/setup/uninstall.cc at 7408d28a, ProcessPathPrefixFilter
// (L143-175); Squirrel.Windows, src/Squirrel/Utility.cs at 35b1a0b5,
// EnumerateProcesses (L783-815). So does this: a holder whose process
// cannot be opened or read is treated as any other program (it is named,
// or the general sentence is shown), and the refusal never depends on it.
// The path is compared, never shown or logged. Garim is recognised when
// the path Windows reports for the process equals the installed host's
// (ASCII case ignored); a copy of the same name running from elsewhere is
// not. What Windows reports for a start through a short (8.3) path or a
// link to the folder is not measured; where it differs, Garim is named
// like any other program. Not checked: the record's start time (a process
// id reused in the milliseconds between Restart Manager's answer and the
// open would get one wrong sentence; none of the three checks it either).
// No Exit stands inside the try..finally: the handle is always closed.
function HolderIsGarim(const Holder: THolder): Boolean;
var
  Process: Cardinal;
begin
  Result := False;
  if Holder.ProcessId = 0 then
    Exit;
  Process := OpenProcess(ProcessQueryLimitedInformation, 0, Holder.ProcessId);
  if Process = 0 then
    Exit;
  try
    Result := IsInstalledHost(Process);
  finally
    CloseHandle(Process);
  end;
end;

function NameListed(var Names: TArrayOfString; Count: Integer; const Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 0 to Count - 1 do
    if CompareText(Names[I], Name) = 0 then
      Result := True;
end;

// The in-use sentence, and in LogValue what the log says of the holders:
// "garim" when Garim itself holds a file; else up to three names of the
// user's own session, joined by "; "; else "other-account" when a holder
// is in another session or its session is unknown; else "unknown".
// Services and critical processes are not counted, whatever their session
// (the type is decided first). A name of another session is never used,
// shown or logged: the session is decided before the name is looked at.
function HolderSentence(var LogValue: String): String;
var
  Holders: THolders;
  Names: TArrayOfString;
  Mine: Cardinal;
  MineKnown, Elsewhere: Boolean;
  Name, Shown: String;
  I, Count: Integer;
begin
  if not ReadHolders(Holders) then
    SetArrayLength(Holders, 0);
#ifdef TestHooks
  LogRecords(Holders);
#endif
  MineKnown := OwnSession(Mine);
  Elsewhere := False;
  Count := 0;
  SetArrayLength(Names, GetArrayLength(Holders));
  for I := 0 to GetArrayLength(Holders) - 1 do begin
    if (Holders[I].AppType <> RmService) and (Holders[I].AppType <> RmCritical) then begin
      if not MineKnown or (Holders[I].Session = UnknownSession) or (Holders[I].Session <> Mine) then
        Elsewhere := True
      else begin
        Name := CleanName(Holders[I].Name);
        if HolderIsGarim(Holders[I]) then begin
          LogValue := HolderGarim;
          Result := CustomMessage('InUseGarim');
          Exit;
        end;
        if (Name <> '') and not NameListed(Names, Count, Name) then begin
          Names[Count] := Name;
          Count := Count + 1;
        end;
      end;
    end;
  end;
  if Count > 0 then begin
    LogValue := Names[0];
    Shown := Names[0];
    for I := 1 to Count - 1 do
      if I < ShownNames then begin
        LogValue := LogValue + '; ' + Names[I];
        Shown := Shown + ', ' + Names[I];
      end;
    if Count > ShownNames then
      Result := FmtMessage(CustomMessage('InUseNamedMore'), [Shown])
    else
      Result := FmtMessage(CustomMessage('InUseNamed'), [Shown]);
  end else if Elsewhere then begin
    LogValue := 'other-account';
    Result := CustomMessage('InUseOtherAccount');
  end else begin
    LogValue := 'unknown';
    Result := CustomMessage('InUseGeneric');
  end;
end;

// --- Refusals ---

// Whether this run was asked to close programs. /CLOSEAPPLICATIONS turns
// on Inno Setup's own Restart Manager step whatever CloseApplications
// says; that step logs the name of every holder, of any session, and in a
// silent run shuts the holders down (at tag is-6_7_1: Setup.MainFunc.pas
// L3256-3257 and L3702-3703; Setup.WizardForm.pas L2655-2668 and
// L2084-2091; Setup.Install.HelperFunc.pas L542-549). A /LOADINF= file
// sets the same through its [Setup] values CloseApplications and
// ForceCloseApplications (Setup.MainFunc.pas L747-749), read here with
// the same GetIniBool. /FORCECLOSEAPPLICATIONS alone starts no step (it
// only forces the shutdown the first switch starts) but asks for closing,
// so it is refused too. The engine compares a switch's whole text without
// case (SameText, Setup.MainFunc.pas L3241-3261), so a switch written
// with "=value" sets nothing and is not matched here either.
// RmSessionStarted is the engine's own answer: True when it started its
// Restart Manager session at start-up (Setup.MainFunc.pas L3702-3712;
// Setup.ScriptFunc.pas L1293-1296), whatever turned it on. It is asked
// because the engine read the /LOADINF= file once, at start-up
// (L3332-3333): a file changed or locked since would pass the reading
// here. The switches and the file are still read because
// /FORCECLOSEAPPLICATIONS starts no session and is refused all the same.
function AsksToClosePrograms: Boolean;
var
  I: Integer;
  Param, InfFile: String;
begin
  Result := RmSessionStarted;
  for I := 1 to ParamCount do begin
    Param := ParamStr(I);
    if (CompareText(Param, '/CLOSEAPPLICATIONS') = 0) or (CompareText(Param, '/FORCECLOSEAPPLICATIONS') = 0) then
      Result := True
    else if CompareText(Copy(Param, 1, 9), '/LOADINF=') = 0 then begin
      InfFile := ExpandFileName(Copy(Param, 10, Length(Param)));
      if GetIniBool('Setup', 'CloseApplications', False, InfFile) or
         GetIniBool('Setup', 'ForceCloseApplications', False, InfFile) then
        Result := True;
    end;
  end;
end;

// --- The update mode ---

// Whether Setup was given Inno Setup's own parameter /SPAWNWND=: the
// elevated instance Inno Setup starts from a non-elevated first process
// has it, and with it ExecAsOriginalUser asks that process to start a
// program and never starts one in this process (at tag is-6_7_1:
// Setup.MainFunc.pas L2726-2760 writes it, L3309-3316 parses it and starts
// the spawn client; Setup.SpawnClient.pas L150-154 runs a program in the
// current process only without one). ParamStr hides the parameter;
// {param:} reads the whole command line (ExpandParamConst, L973-977). A
// Setup started already elevated has none.
function HasFirstProcess: Boolean;
#ifdef TestHooks
var
  Hooked: Cardinal;
#endif
begin
  Result := ExpandConstant('{param:SPAWNWND}') <> '';
#ifdef TestHooks
  // Test builds only: FirstProcessIs (1) stands in for the parameter, which
  // a Setup the tests start from their elevated shell does not have.
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'FirstProcessIs', Hooked) and (Hooked = 1) then
    Result := True;
#endif
end;

// Whether /SUPPRESSMSGBOXES is among the parameters, compared as
// AsksToClosePrograms compares its switches.
function BoxesSuppressed: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/SUPPRESSMSGBOXES') = 0 then
      Result := True;
end;

// Whether Garim asked for this run as an update: one of the two switches
// is given with a value, the run is silent with message boxes suppressed,
// and a non-elevated first process exists to start Garim again. Elsewhere
// the switches mean nothing and Setup is the Setup a person starts.
function UpdateMode: Boolean;
begin
  Result := ((ExpandConstant('{param:' + UpdateEventSwitch + '}') <> '') or
    (ExpandConstant('{param:' + UpdateHostSwitch + '}') <> '')) and WizardSilent and BoxesSuppressed and HasFirstProcess;
end;

// Whether Name is the prefix and then exactly UpdateEventDigits lowercase
// hexadecimal digits.
function IsEventName(const Name: String): Boolean;
var
  I: Integer;
begin
  Result := (Length(Name) = Length(UpdateEventPrefix) + UpdateEventDigits) and
    (Copy(Name, 1, Length(UpdateEventPrefix)) = UpdateEventPrefix);
  if Result then
    for I := Length(UpdateEventPrefix) + 1 to Length(Name) do
      if not (((Name[I] >= '0') and (Name[I] <= '9')) or ((Name[I] >= 'a') and (Name[I] <= 'f'))) then
        Result := False;
end;

// Whether Id is 1 to 10 decimal digits, not all zeros, at most 4294967295:
// a process id a Cardinal holds. Digits of equal length compare as text
// as they do as numbers.
function IsHostId(const Id: String): Boolean;
var
  I: Integer;
  NonZero: Boolean;
begin
  Result := (Length(Id) >= 1) and (Length(Id) <= 10);
  NonZero := False;
  for I := 1 to Length(Id) do begin
    if (Id[I] < '0') or (Id[I] > '9') then
      Result := False
    else if Id[I] <> '0' then
      NonZero := True;
  end;
  if not NonZero then
    Result := False;
  if (Length(Id) = 10) and (Id > '4294967295') then
    Result := False;
end;

// The mode's two arguments, checked: the event's name and Garim's process
// id. False when a switch is missing or either fails its rule. Each is the
// first such parameter, as {param:} reads it.
function UpdateArguments(var EventName: String; var HostId: Cardinal): Boolean;
var
  Id: String;
  I: Integer;
begin
  EventName := ExpandConstant('{param:' + UpdateEventSwitch + '}');
  Id := ExpandConstant('{param:' + UpdateHostSwitch + '}');
  HostId := 0;
  Result := IsEventName(EventName) and IsHostId(Id);
  if Result then
    for I := 1 to Length(Id) do
      HostId := HostId * 10 + Cardinal(Ord(Id[I]) - Ord('0'));
end;

// The session Setup runs in. Unlike OwnSession, which names nobody from
// session 0, session 0 is a session here: it is compared with Garim's, and
// a Setup started over SSH or by a service is in it.
function SetupSession(var Session: Cardinal): Boolean;
#ifdef TestHooks
var
  Hooked: Cardinal;
#endif
begin
  Result := ProcessIdToSessionId(GetCurrentProcessId, Session);
#ifdef TestHooks
  // Test builds only: OwnSessionIs stands in for it, as for OwnSession.
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'OwnSessionIs', Hooked) then begin
    Session := Hooked;
    Result := True;
  end;
#endif
end;

// How long Garim is given to end once asked.
function HostExitBound: Cardinal;
#ifdef TestHooks
var
  Hooked: Cardinal;
#endif
begin
  Result := HostExitBoundMs;
#ifdef TestHooks
  // Test builds only: HostExitBoundMs, so that a Garim that stays is
  // waited for briefly.
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'HostExitBoundMs', Hooked) then
    Result := Hooked;
#endif
end;

// Whether the process behind Process has ended, without waiting.
function HasEnded(Process: Cardinal): Boolean;
begin
  Result := WaitForSingleObject(Process, 0) = WaitObject0;
end;

// Asks Garim to close and waits for its end. '' when the files may now be
// probed: Garim ended after it was asked, or had ended before (nothing is
// asked then). Otherwise the refusal's token: host-not-asked (the id names
// a process of another session, or a live program that is not the
// installed host, or the process or the event cannot be opened while it
// lives) or host-stayed (asked, and not ended within the bound). Sets
// UpdateAsked when the event was set. Garim is closed by nobody: it closes
// itself when its event is set (ADR-0010, ADR-0027).
// A process of another session is not waited on, its path is not read
// and its event is not set (ADR-0027): its session is asked first, and
// again once the open handle keeps the id from being reused. (Windows'
// session query itself opens the process for query, and an id reused
// between that query and the open is opened and then only asked its
// session.) A failed first query is taken for a process that has gone (its
// error is not known): nothing is asked or started, and if it lives the
// last probe finds its file held. Where the program is not the
// installed host, or its event cannot be opened or set, a process that
// has ended meanwhile is gone instead. No Exit
// stands anywhere in this function, so each handle's finally runs and the
// process is closed before the last probe.
function AskHostToClose(const EventName: String; HostId: Cardinal): String;
var
  Mine, HostSession, Process, Event: Cardinal;
begin
  Result := '';
  if not ProcessIdToSessionId(HostId, HostSession) then
    Result := ''
  else if not SetupSession(Mine) or (HostSession <> Mine) then begin
#ifdef TestHooks
    Log('garim-test-update: other-session');
#endif
    Result := 'host-not-asked';
  end else begin
    Process := OpenProcess(ProcessSynchronize or ProcessQueryLimitedInformation, 0, HostId);
    if Process = 0 then begin
      if DLLGetLastError <> ErrorInvalidParameter then
        Result := 'host-not-asked';
    end else begin
      try
        if not ProcessIdToSessionId(HostId, HostSession) or (HostSession <> Mine) then begin
#ifdef TestHooks
          Log('garim-test-update: other-session');
#endif
          Result := 'host-not-asked';
        end else if HasEnded(Process) then begin
#ifdef TestHooks
          Log('garim-test-update: ended-before');
#endif
        end else if not IsInstalledHost(Process) then begin
#ifdef TestHooks
          Log('garim-test-update: not-host');
#endif
          if not HasEnded(Process) then
            Result := 'host-not-asked';
        end else begin
          Event := OpenEventW(EventModifyState, 0, EventName);
          if Event = 0 then begin
#ifdef TestHooks
            Log('garim-test-update: no-event');
#endif
          end else begin
            try
              UpdateAsked := SetEvent(Event);
            finally
              CloseHandle(Event);
            end;
          end;
          if UpdateAsked then begin
            if WaitForSingleObject(Process, HostExitBound) <> WaitObject0 then
              Result := 'host-stayed';
          end else if not HasEnded(Process) then
            Result := 'host-not-asked';
        end;
      finally
        CloseHandle(Process);
      end;
    end;
  end;
end;

// Whether a higher version of Garim is installed; Installed is its version.
function IsDowngrade(var Installed: String): Boolean;
begin
  Result := RegQueryStringValue(HKLM64, UninstallKey, 'DisplayVersion', Installed) and
    VersionIsHigher(Installed, '{#AppVersion}');
end;

// The sentence and token of the first reason to install nothing, or ''.
// Each is logged as "garim-refusal: <token>" with details that name no
// user or path; only in-use names programs, those of the user's own
// session (HolderSentence). Quiet logs nothing and stops after the runtime
// check: it only asks whether runtime-missing is the first reason, so the
// later checks (the in-use probe waits up to four seconds) are left to
// PrepareToInstall, which asks again with the log.
function Refusal(var Token: String; Quiet: Boolean): String;
var
  Problem, Found32, Found64, Installed, Holders, EventName, Asked: String;
  Qualifies32, Qualifies64: Boolean;
  HostId: Cardinal;
begin
  Token := '';
  Result := '';
  if AsksToClosePrograms then begin
    Token := 'close-applications';
    if not Quiet then
      Log('garim-refusal: close-applications');
    Result := CustomMessage('NoCloseApplications');
    Exit;
  end;
  // The update mode exists only in a silent run with message boxes
  // suppressed, so its own refusals are shown to nobody: their text is the
  // token, which reaches only a log the caller asked for. Never empty,
  // which would let the install go on.
  if UpdateMode and not UpdateArguments(EventName, HostId) then begin
    Token := 'update-arguments';
    if not Quiet then
      Log('garim-refusal: update-arguments');
    Result := 'garim-update: update-arguments';
    Exit;
  end;
  if CompareText(RemoveBackslashUnlessRoot(WizardDirValue), RemoveBackslashUnlessRoot(FixedDir)) <> 0 then begin
    Token := 'dir';
    if not Quiet then
      Log('garim-refusal: dir (a directory other than the fixed one was given)');
    Result := CustomMessage('WrongDirectory');
    Exit;
  end;
  Problem := ProgramFilesProblem;
  if Problem = '' then
    Problem := TreeProblem(FixedDir, 'Garim');
  if Problem <> '' then begin
    Token := 'acl';
    if not Quiet then
      Log('garim-refusal: acl (' + Problem + ')');
    Result := CustomMessage('DirectoryNotSafe');
    Exit;
  end;
  Qualifies32 := RuntimeQualifies(HKLM32, RuntimeKey, Found32);
  Qualifies64 := RuntimeQualifies(HKLM64, RuntimeKey, Found64);
  // No continuation line may begin with an opening bracket: Inno Setup
  // reads such a line as a section tag, in [Code] too.
  if not Quiet then
    Log('garim-runtime: ' + IntToStr(RuntimeMinMajor) + '.' + IntToStr(RuntimeMinMinor) +
      ' required; 32-bit view ' + Found32 + ', 64-bit view ' + Found64);
  if not Qualifies32 and not Qualifies64 then begin
    Token := 'runtime-missing';
    if not Quiet then
      Log('garim-refusal: runtime-missing');
    Result := CustomMessage('RuntimeMissing');
    Exit;
  end;
  if Quiet then
    Exit;
  if IsDowngrade(Installed) then begin
    Token := 'downgrade';
    Log('garim-refusal: downgrade (installed ' + Installed + ', this is {#AppVersion})');
    Result := CustomMessage('Downgrade');
    Exit;
  end;
  // The update mode, after every check that needs nothing free: the two
  // filters are probed while Garim still runs, so that a held filter
  // refuses before Garim is asked to close. Garim is not expected to hold
  // a filter: its host lists cameras through Media Foundation and its
  // capture process opens them through it (neither measured for the
  // filters' files while it captures); a program that does hold one is
  // named by the Garim that stays, not here. Then Garim is asked to close
  // and waited for; the last probe below finds its file free, or a
  // program that holds it.
  if UpdateMode then begin
    if AnyHeld(1) then begin
      Token := 'in-use';
      Log('garim-refusal: in-use');
      Result := 'garim-update: in-use';
      Exit;
    end;
    Asked := AskHostToClose(EventName, HostId);
    if Asked <> '' then begin
      Token := Asked;
      Log('garim-refusal: ' + Asked);
      Result := 'garim-update: ' + Asked;
      Exit;
    end;
  end;
  // Last: the only check that waits, and the others do not need the
  // files to be free. The holders' names reach the log the caller asked
  // for, and Inno Setup logs the sentence too ("PrepareToInstall failed").
  if AnyHeld(0) then begin
    Token := 'in-use';
    Log('garim-refusal: in-use');
    Result := HolderSentence(Holders);
    Log('garim-holders: ' + Holders);
    if UpdateMode then begin
      UpdateLastProbeHeld := True;
      UpdateHeldByGarim := Holders = HolderGarim;
    end;
  end;
end;

// Whether the runtime page is to be offered, a silent run aside: the
// runtime is the only reason to refuse among close-applications, dir, acl,
// runtime-missing and downgrade (a machine that will be refused anyway is
// not first sent to install Microsoft's runtime). The in-use probe, which
// waits, is not asked: what holds a file can change before the install.
// Refusal checks runtime-missing before downgrade, so a machine with a
// newer Garim AND no runtime (rare: a newer Garim was installed with the
// runtime, which was removed since) is refused with runtime-missing and
// Microsoft's address, without the page, and would be refused for the
// downgrade at the next run.
function RuntimePageWanted: Boolean;
var
  Token, Installed: String;
begin
  Refusal(Token, True);
  Result := (Token = 'runtime-missing') and not IsDowngrade(Installed);
end;

// --- The address ---

// The one place an address box is made: read-only, holding Microsoft's
// address, on Parent. The Preparing page keeps its own, for a run that
// reaches the refusal without the runtime page.
function NewAddressEdit(Parent: TWinControl): TNewEdit;
begin
  Result := TNewEdit.Create(WizardForm);
  Result.Parent := Parent;
  Result.ReadOnly := True;
  Result.Text := RuntimeAddress;
end;

// Made once, hidden; shown by CurPageChanged when this run's refusal is
// runtime-missing, so Back and Next never add a second one.
procedure CreateRuntimeControls;
begin
  RuntimeAddressEdit := NewAddressEdit(WizardForm.PreparingPage);
  RuntimeAddressEdit.Visible := False;
end;

// Under the Preparing page's sentence, which Setup sizes per message.
procedure ShowRuntimeAddress(Show: Boolean);
begin
  RuntimeAddressEdit.Visible := Show;
  if not Show then
    Exit;
  RuntimeAddressEdit.Left := WizardForm.PreparingLabel.Left;
  RuntimeAddressEdit.Top := WizardForm.PreparingLabel.Top + WizardForm.PreparingLabel.Height + ScaleY(8);
  RuntimeAddressEdit.Width := WizardForm.PreparingPage.Width - RuntimeAddressEdit.Left;
end;

// --- Microsoft's runtime package: the run directory ---

function RuntimeIsInstalled: Boolean;
var
  Found: String;
begin
  Result := RuntimeQualifies(HKLM32, RuntimeKey, Found) or RuntimeQualifies(HKLM64, RuntimeKey, Found);
end;

function RunDirFile: String;
begin
  Result := RunDir + '\' + RuntimeFileName;
end;

// Removes the run directory this Setup made, if any. No directory is
// removed by a name pattern: a run directory a killed Setup left stays
// until an administrator deletes it (README), as Inno Setup's own run
// directory is never swept by a later Setup (it is named "is-" and a
// random part, SetupLdrAndSetup.InstFunc.pas L176 at tag is-6_7_1, and
// nothing in its source enumerates one left behind).
// When the removal fails (a program holds the file open: users may read
// it), RunDir is kept, so that the next call, at the latest the one in
// DeinitializeSetup, tries again.
procedure RemoveRunDir;
begin
  RunCopyVerified := False;
  if RunDir = '' then
    Exit;
  if DelTree(RunDir, True, True, True) then begin
    RunDir := '';
    if RunDirRemovalFailed then
      Log('garim-runtime-copy: the run directory is removed');
    RunDirRemovalFailed := False;
  end else begin
    Log('garim-runtime-copy: the run directory could not be removed yet');
    RunDirRemovalFailed := True;
  end;
end;

// The removal right after Microsoft's installer has ended: something
// (Microsoft's bundle finishing, a scanner) can hold the file for moments
// after the exit (seen on Windows 11 ARM64 in two runs of four), so a held
// file gets DelayDeleteFile's 13 tries before the later removals (Next,
// the end of Setup) are left to it. 13 is the count Inno Setup itself uses
// for a file in use (at tag is-6_7_1: Setup.Uninstall.pas L273 and L458,
// Setup.DownloadFileFunc.pas L433, each DelayDeleteFile(..., 13, 50, 250)).
// The script's DelayDeleteFile waits 250 ms before every retry
// (Setup.ScriptFunc.pas L950 passes 250, 250 to the delays that
// SetupLdrAndSetup.InstFunc.pas L251-266 takes as parameters), so this
// is about three seconds on the wizard's thread, while the page still
// says that Microsoft's installer is running and its buttons are off.
procedure RemoveRunDirAfterInstaller;
begin
  RemoveRunDir;
  if RunDir = '' then
    Exit;
  DelayDeleteFile(RunDirFile, 13);
  RemoveRunDir;
end;

// The last removal, when Setup ends: RemoveRunDir; if the file is still
// held, DelayDeleteFile's 13 tries of the file (about three seconds, as in
// RemoveRunDirAfterInstaller), then the directory again; if it still
// stands, the file and then the directory are marked for deletion at the
// next restart. Inno Setup's own uninstaller does the same for a file in
// use (at tag is-6_7_1): it marks the file with RestartReplace and an
// empty second name (Setup.UninstallLog.pas L625-642), and later the
// file's directory with MoveFileEx, no new name and
// MOVEFILE_DELAY_UNTIL_REBOOT (LoggedRestartDeleteDir,
// Setup.UninstallLog.pas L273-283). The script's RestartReplace calls
// MoveFileEx with MOVEFILE_DELAY_UNTIL_REBOOT and MOVEFILE_REPLACE_EXISTING
// (Setup.InstFunc.pas L228-248), and an empty second name becomes no new
// name (Setup.RedirFunc.pas L414-417), so it marks a file or a directory
// for deletion; MOVEFILE_REPLACE_EXISTING has nothing to replace then.
// Microsoft, "MoveFileExW": "If lpExistingFileName
// refers to a directory, the system removes the directory at restart only
// if the directory is empty"; the file is registered first. This needs an
// administrator, which Setup is.
procedure RemoveRunDirAtEnd;
begin
  RemoveRunDir;
  if RunDir = '' then
    Exit;
  DelayDeleteFile(RunDirFile, 13);
  RemoveRunDir;
  if RunDir = '' then
    Exit;
  try
    if FileExists(RunDirFile) then
      RestartReplace(RunDirFile, '');
    RestartReplace(RunDir, '');
    Log('garim-runtime-copy: the run directory is removed at the next restart');
  except
    Log('garim-runtime-copy: the run directory could not be removed or marked for removal');
  end;
  RunDir := '';
end;

// Makes a new run directory: a child of Program Files, so only
// administrators, SYSTEM and TrustedInstaller write it, the same rules
// ProgramFilesProblem has found in Program Files before the page was
// offered. CreateDirectoryW fails when the name exists, so no directory or
// junction made earlier can be taken over; the result is checked as Garim's
// own directory is. Returns why not, or ''.
function MakeRunDir: String;
var
  Path: String;
begin
  // One run directory at a time: one that could not be removed yet is
  // tried again, and kept track of, rather than forgotten.
  RemoveRunDir;
  if RunDir <> '' then begin
    Result := 'an earlier run directory could not be removed yet';
    Exit;
  end;
  Path := ExpandConstant('{commonpf64}') + '\' + RunDirPrefix +
    Format('%.4x%.4x%.4x%.4x', [Random($10000), Random($10000), Random($10000), Random($10000)]);
  if not CreateDirectoryW(Path, 0) then begin
    Result := 'the run directory could not be made, error ' + IntToStr(DLLGetLastError);
    Exit;
  end;
  RunDir := Path;
  Result := DirectoryProblem(RunDir, 'the run directory');
end;

// Path as GetFinalPathNameByHandleW would write it ('\\?\' and the long
// form), or '' when it cannot be read. {tmp} can hold a short name.
function ExpectedFinalPath(const Path: String): String;
var
  Chars: Cardinal;
begin
  Result := StringOfChar(#0, 1024);
  Chars := GetLongPathNameW(Path, Result, 1024);
  if (Chars = 0) or (Chars >= 1024) then
    Result := ''
  else
    Result := '\\?\' + Copy(Result, 1, Chars);
end;

function FinalPath(Handle: Cardinal): String;
var
  Chars: Cardinal;
begin
  Result := StringOfChar(#0, 1024);
  Chars := GetFinalPathNameByHandleW(Handle, Result, 1024, 0);
  if (Chars = 0) or (Chars >= 1024) then
    Result := ''
  else
    Result := Copy(Result, 1, Chars);
end;

// Why the opened source may not be copied, or ''; Size is its size. A
// regular file on a disk, not a reparse point, with one link (a hard link
// to a file the user cannot read is refused), at most MaxRuntimeBytes,
// read from the handle (as Inno Setup reads a directory it opened with
// read sharing and FILE_FLAG_OPEN_REPARSE_POINT before it deletes it,
// Setup.MainFunc.pas L1516-1524 at tag is-6_7_1). The final path is
// compared too, but it is not what protects: only a copy that passed the
// rule in the run directory is ever run.
function SourceProblem(Handle: Cardinal; const Source: String; var Size: Cardinal): String;
var
  Information: TFileInformation;
  Final: String;
begin
  Result := '';
  Size := 0;
  if GetFileType(Handle) <> FILE_TYPE_DISK then
    Result := 'not a file on a disk'
  else if not GetFileInformationByHandle(Handle, Information) then
    Result := 'its information could not be read, error ' + IntToStr(DLLGetLastError)
  else if (Information.Attributes and (ReparsePointAttribute or DirectoryAttribute)) <> 0 then
    Result := 'a reparse point or a directory'
  else if Information.Links <> 1 then
    Result := 'it has more than one link'
  else if (Information.SizeHigh <> 0) or (Information.SizeLow = 0) or (Information.SizeLow > MaxRuntimeBytes) then
    Result := 'empty or larger than 64 MB'
  else begin
    Final := FinalPath(Handle);
    if (Final = '') or (AnsiLowercase(Final) <> AnsiLowercase(ExpectedFinalPath(Source))) then
      Result := 'it is not where it was downloaded'
    else
      Size := Information.SizeLow;
  end;
end;

// Copies exactly Size bytes from the open Source handle into a new file
// Target, never more; ReadFile ending early is a failure.
function CopyFromHandle(Source: Cardinal; const Target: String; Size: Cardinal): String;
var
  Handle, Copied, Wanted, Done, Written: Cardinal;
  Buffer: String;
begin
  Result := '';
  Handle := CreateFileW(Target, GENERIC_WRITE, 0, 0, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, 0);
  if Handle = INVALID_HANDLE_VALUE then begin
    Result := 'the copy could not be made, error ' + IntToStr(DLLGetLastError);
    Exit;
  end;
  try
    // Two bytes a character: the buffer holds CopyChunkBytes.
    Buffer := StringOfChar(#0, CopyChunkBytes div 2);
    Copied := 0;
    while (Result = '') and (Copied < Size) do begin
      Wanted := Size - Copied;
      if Wanted > CopyChunkBytes then
        Wanted := CopyChunkBytes;
      if not ReadFile(Source, Buffer, Wanted, Done, 0) or (Done = 0) or (Done > Wanted) then
        Result := 'reading stopped early'
      else if not WriteFile(Handle, Buffer, Done, Written, 0) or (Written <> Done) then
        Result := 'writing the copy failed'
      else
        Copied := Copied + Done;
    end;
  finally
    CloseHandle(Handle);
  end;
end;

// Copies the downloaded file at Source into a new run directory THROUGH
// one handle opened with read sharing only, so the bytes in the run
// directory are those of the file that was checked, whatever the path is
// made to point at afterwards (WireGuard acts on the opened handle in the
// same way: WireGuard/wireguard-windows, conf/path_windows.go L64-124 at
// 6ece77bc). On failure the run directory is removed.
function CopyIntoRunDir(const Source: String): Boolean;
var
  Handle, Size: Cardinal;
  Why: String;
begin
  Handle := CreateFileW(Source, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, 0);
  if Handle = INVALID_HANDLE_VALUE then
    Why := 'the downloaded file could not be opened, error ' + IntToStr(DLLGetLastError)
  else begin
    try
      Why := SourceProblem(Handle, Source, Size);
      if Why = '' then
        Why := MakeRunDir;
      if Why = '' then
        Why := CopyFromHandle(Handle, RunDirFile, Size);
    finally
      CloseHandle(Handle);
    end;
  end;
  Result := Why = '';
  if Result then
    Log('garim-runtime-copy: ok')
  else begin
    Log('garim-runtime-copy: failed (' + Why + ')');
    RemoveRunDir;
  end;
end;

// --- Microsoft's runtime package: is it Microsoft's redistributable? ---

// The display name the signer must have: Microsoft Corporation.
function ExpectedSignerName: String;
#ifdef TestHooks
var
  Hooked: String;
#endif
begin
  Result := MicrosoftSigner;
#ifdef TestHooks
  // Test builds only: ExpectedSigner replaces the name, so that a test can
  // see a file refused for its signer's name. It cannot make a file pass
  // that does not chain to Microsoft's 2011 application root: the chain
  // test runs first and is not hooked.
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'ExpectedSigner', Hooked) then
    Result := Hooked;
#endif
end;

// Why the verified signer of the state is not Microsoft's, or '': the
// signer's chain ends in Microsoft's 2011 application root, and the
// signer's display name is exactly Microsoft Corporation. Both read from
// the state WinVerifyTrust left, so they describe the signature it
// verified.
function SignerProblem(State: Cardinal): String;
var
  Signer, SignerBytes, Chain, ProviderCert, Certificate, Chars: Cardinal;
  Para: TChainPolicyPara;
  Status: TChainPolicyStatus;
  Name: String;
begin
  Result := 'not-microsoft (the signer cannot be read)';
  Signer := WTHelperGetProvSignerFromChain(WTHelperProvDataFromStateData(State), 0, 0, 0);
  if Signer = 0 then
    Exit;
  ReadCardinal(SignerBytes, Signer, 4);
  if SignerBytes < SignerMinBytes then
    Exit;
  ReadCardinal(Chain, Signer + SignerChainOffset, 4);
  ProviderCert := WTHelperGetProvCertFromChain(Signer, 0);
  if (Chain = 0) or (ProviderCert = 0) then
    Exit;
  // CRYPT_PROVIDER_CERT: cbStruct, then pCert.
  ReadCardinal(Certificate, ProviderCert + 4, 4);
  if Certificate = 0 then
    Exit;
  Para.StructSize := 12;
  Para.Flags := MicrosoftApplicationRoot;
  Para.ExtraPolicyPara := 0;
  Status.StructSize := 20;
  Status.Error := $FFFFFFFF;
  if not CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_MICROSOFT_ROOT, Chain, Para, Status) or
     (Status.Error <> 0) then begin
    Result := 'not-microsoft (the chain does not end in Microsoft''s application root, 0x' + Format('%.8x', [Status.Error]) + ')';
    Exit;
  end;
  Name := StringOfChar(#0, 256);
  Chars := CertGetNameStringW(Certificate, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, 0, Name, 256);
  if (Chars > 0) and (Chars <= 256) then
    Name := Copy(Name, 1, Chars - 1)
  else
    Name := '';
  // The signer's name is another party's text: compared, never logged.
  if Name <> ExpectedSignerName then
    Result := 'not-microsoft (the signer is not Microsoft Corporation)'
  else
    Result := '';
end;

// The first three tests of the rule on the file at Path, logged as
// "garim-runtime-signature: ok | invalid (...) | not-microsoft (...)".
// WinVerifyTrust checks the Authenticode signature with no network
// retrieval (as Omaha does when no network is allowed,
// google/omaha signaturevalidator.cc L470-518 at c3e428cc); its state
// is closed on every path. The file info and its path live in memory
// of Windows' own (GlobalAlloc), as transgui's script places them.
function SignedByMicrosoft(const Path: String): Boolean;
var
  Action: TGuidValue;
  Data: TWintrustData;
  FileInfo: TWintrustFileInfo;
  FileInfoMemory, PathMemory: Cardinal;
  Verdict: Integer;
  Why: String;
begin
  // WINTRUST_ACTION_GENERIC_VERIFY_V2, {00AAC56B-CD44-11D0-8CC2-00C04FC295EE}.
  Action.Part1 := $00AAC56B;
  Action.Part2 := $11D0CD44;
  Action.Part3 := $C000C28C;
  Action.Part4 := $EE95C24F;
  PathMemory := GlobalAlloc(GPTR, (Length(Path) + 1) * 2);
  FileInfoMemory := GlobalAlloc(GPTR, WintrustFileInfoBytes);
  // No Exit inside the try: the memory is always freed.
  try
    if (PathMemory = 0) or (FileInfoMemory = 0) or (CopyPathInto(PathMemory, Path, Length(Path) + 1) = 0) then
      Why := 'invalid (no memory for the check)'
    else begin
      FileInfo.StructSize := WintrustFileInfoBytes;
      FileInfo.FilePath := PathMemory;
      FileInfo.FileHandle := 0;
      FileInfo.KnownSubject := 0;
      StoreFileInfo(FileInfoMemory, FileInfo, WintrustFileInfoBytes);
      Data.StructSize := WintrustDataBytes;
      Data.PolicyCallbackData := 0;
      Data.SIPClientData := 0;
      Data.UIChoice := WTD_UI_NONE;
      Data.RevocationChecks := WTD_REVOKE_NONE;
      Data.UnionChoice := WTD_CHOICE_FILE;
      Data.FileInfo := FileInfoMemory;
      Data.StateAction := WTD_STATEACTION_VERIFY;
      Data.StateData := 0;
      Data.URLReference := 0;
      Data.ProviderFlags := WTD_CACHE_ONLY_URL_RETRIEVAL;
      Data.UIContext := 0;
      Data.SignatureSettings := 0;
      Verdict := WinVerifyTrust(INVALID_HANDLE_VALUE, Action, Data);
      try
        if Verdict <> 0 then
          Why := 'invalid (0x' + Format('%.8x', [Verdict]) + ')'
        else
          Why := SignerProblem(Data.StateData);
      finally
        Data.StateAction := WTD_STATEACTION_CLOSE;
        WinVerifyTrust(INVALID_HANDLE_VALUE, Action, Data);
      end;
    end;
  finally
    if FileInfoMemory <> 0 then
      GlobalFree(FileInfoMemory);
    if PathMemory <> 0 then
      GlobalFree(PathMemory);
  end;
  Result := Why = '';
  if Result then
    Log('garim-runtime-signature: ok')
  else
    Log('garim-runtime-signature: ' + Why);
end;

// The ProductName of the version resource's first translation, or ''.
function ProductName(const Path: String): String;
var
  Ignored, Bytes, Value, ValueChars, Translation, Chars: Cardinal;
  Block: String;
begin
  Result := '';
  Bytes := GetFileVersionInfoSizeW(Path, Ignored);
  if (Bytes = 0) or (Bytes > 1048576) then
    Exit;
  // Two bytes a character, one more for an odd size.
  Block := StringOfChar(#0, Bytes div 2 + 1);
  if not GetFileVersionInfoW(Path, 0, Bytes, Block) then
    Exit;
  // For a value that is not text, ValueChars counts bytes.
  if not VerQueryValueW(Block, '\VarFileInfo\Translation', Value, ValueChars) or (ValueChars < 4) then
    Exit;
  ReadCardinal(Translation, Value, 4);
  if not VerQueryValueW(Block, '\StringFileInfo\' + Format('%.4x%.4x', [Translation and $FFFF, Translation shr 16]) +
     '\ProductName', Value, ValueChars) or (Value = 0) then
    Exit;
  Chars := lstrlenW(Value);
  if (Chars = 0) or (Chars > ValueChars) then
    Exit;
  SetLength(Result, Chars);
  RtlMoveMemory(Result, Value, Chars * 2);
end;

// The fourth test, on the version resource the signature covers: the
// file is the Visual C++ redistributable of this Setup's architecture and
// at least the runtime Garim needs. Logged as "garim-runtime-identity:
// ok | not-the-redistributable (...)".
function IsTheRedistributable(const Path: String): Boolean;
var
  Name: String;
  VersionMS, VersionLS, Major, Minor: Cardinal;
begin
  Result := False;
  Name := ProductName(Path);
  if Copy(Name, 1, Length(ProductNamePrefix)) <> ProductNamePrefix then
    Log('garim-runtime-identity: not-the-redistributable (the product name)')
  else if Pos(Lowercase(' Redistributable (' + RuntimeArchName + ')'), Lowercase(Name)) = 0 then
    Log('garim-runtime-identity: not-the-redistributable (another architecture)')
  else if not GetVersionNumbers(Path, VersionMS, VersionLS) then
    Log('garim-runtime-identity: not-the-redistributable (no version)')
  else begin
    Major := VersionMS shr 16;
    Minor := VersionMS and $FFFF;
    Result := (Major > RuntimeMinMajor) or ((Major = RuntimeMinMajor) and (Minor >= RuntimeMinMinor));
    if Result then
      Log('garim-runtime-identity: ok')
    else
      Log('garim-runtime-identity: not-the-redistributable (version ' + IntToStr(Major) + '.' + IntToStr(Minor) + ')');
  end;
end;

// The whole rule: the file is Microsoft's redistributable only when all
// four tests pass (ADR-0010's amendment of 2026-12-08).
function RuntimeIsMicrosofts(const Path: String): Boolean;
begin
  Result := SignedByMicrosoft(Path);
  if Result then
    Result := IsTheRedistributable(Path);
end;

// --- Microsoft's runtime package: the download and the run ---

// The address the button requests: Microsoft's, which the page shows.
function RuntimeUrl: String;
#ifdef TestHooks
var
  Hooked: String;
#endif
begin
  Result := RuntimeAddress;
#ifdef TestHooks
  // Test builds only: the tests point the download at a listener of
  // their own on the loopback.
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'RuntimeUrl', Hooked) then
    Result := Hooked;
#endif
end;

// The one request Setup makes, through Inno Setup's download page, which
// processes messages itself and has a working Stop button
// (Setup.WizardForm.CustomPages.pas L944-1003 and L1135-1160 at tag
// is-6_7_1; InnoDependencyInstaller downloads the runtime the same way,
// DomGries/InnoDependencyInstaller CodeDependencies.iss L97, L111-127 and
// L295-299 at 212f4ab9). Any failure, the Stop button included, raises
// (Setup.WizardForm.CustomPages.pas L1135-1160: no exception is caught
// there; Setup.DownloadFileFunc.pas raises on an HTTP status outside 2xx,
// L245-249, and on a size that does not match, L476-479). The file lands
// in {tmp}. Called only from the runtime page's button.
// What the engine sends: for each file added to the page one GET, with
// the redirects it follows (Setup.DownloadFileFunc.pas L155-180, the GET
// at L173); no size or date request (those, HEAD at L537, are made only by
// DownloadTemporaryFileSize and DownloadTemporaryFileDate, which this
// script does not call). The user agent is the constant "Inno Setup
// 6.7.1" (L117-121, Shared.Struct.pas L19-20), which a script cannot
// change. An Authorization header is added only for a user name and
// password (L164-170), which Add with an address that holds none never
// gives; this script adds no header.
function DownloadRuntime: Boolean;
begin
  Result := False;
  DownloadPage.Clear;
  DownloadPage.Add(RuntimeUrl, RuntimeFileName, '');
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
      Result := True;
    except
      Result := False;
    end;
  finally
    DownloadPage.Hide;
  end;
  if Result then
    Log('garim-runtime-download: ok')
  else if DownloadPage.AbortedByUser then
    Log('garim-runtime-download: failed (stopped by the user)')
  else
    Log('garim-runtime-download: failed');
end;

// Runs the verified copy and waits for it, from and in the run directory
// (no file beside it can be planted). /passive shows Microsoft's own
// progress window and asks nothing; /norestart leaves a restart to the
// user (Microsoft documents "/install /passive /norestart" for the
// package; InnoDependencyInstaller passes "/passive /norestart",
// CodeDependencies.iss L616 at 212f4ab9). Exec is CreateProcess, not the
// shell. False when it could not be started.
function RunRuntimeInstaller(var ExitCode: Integer): Boolean;
#ifdef TestHooks
var
  Hooked: Cardinal;
#endif
begin
#ifdef TestHooks
  // Test builds only: the exit code stands in for Microsoft's installer,
  // which is then not started.
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'RuntimeInstallerExitCode', Hooked) then begin
    ExitCode := Hooked;
    Result := True;
    Exit;
  end;
#endif
  Result := Exec(RunDir + '\' + RuntimeFileName, '/install /passive /norestart', RunDir, SW_SHOW, ewWaitUntilTerminated, ExitCode);
end;

// What the page does after Microsoft's installer exited with ExitCode and
// the runtime check then found Installed or not: 'done', 'done-restart',
// 'again' (another press runs the same verified copy) or 'failed'. The
// codes are Windows Installer's (Microsoft, "MsiExec.exe and InstMsi.exe
// error messages", learn.microsoft.com/windows/win32/msi/error-codes, read
// 2026-12-08): 0 success; 3010 "A restart is required to complete the
// install"; 1641 "The installer has initiated a restart"; 1638 "Another
// version of this product is already installed"; 1618 "Another
// installation is already in progress"; 1602 "The user canceled
// installation". The runtime check decides, whatever the code: present is
// done (with the restart sentence after 3010 or 1641), missing is
// another try after 1618 or 1602 and a failure otherwise.
function RuntimeOutcome(ExitCode: Integer; Installed: Boolean): String;
begin
  if Installed and ((ExitCode = 3010) or (ExitCode = 1641)) then
    Result := 'done-restart'
  else if Installed then
    Result := 'done'
  else if (ExitCode = 1618) or (ExitCode = 1602) then
    Result := 'again'
  else
    Result := 'failed';
end;

// --- The runtime page ---

// Puts the page's state on its controls, when the page is shown. The
// download page's Hide comes back to the runtime page through SetCurPage,
// which enables Next and Cancel again (Setup.WizardForm.pas L2320-2378 at
// tag is-6_7_1), so CurPageChanged calls this too. The page has Back, to
// the page that says what Setup does. While busy, Next, Back and Cancel
// are disabled; the window's close box then does nothing. Back matters
// because Inno Setup's Exec processes window messages while it waits for
// Microsoft's installer (Setup.InstFunc.pas L597-619), so a live Back
// could leave the page in the middle of that install.
procedure ApplyRuntimePageState;
begin
  if (RuntimePage = nil) or (WizardForm.CurPageID <> RuntimePage.ID) then
    Exit;
  RuntimeButton.Enabled := RuntimeButtonEnabled and not RuntimeBusy;
  RuntimeStatusLabel.Caption := RuntimeStatus;
  RuntimeStatusLabel.AdjustHeight;
  // DisableReadyPage: Next on this page starts the installation, so it
  // says so (Inno Setup's help, DisableReadyPage).
  WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
  WizardForm.NextButton.Enabled := not RuntimeBusy;
  WizardForm.BackButton.Enabled := not RuntimeBusy;
  WizardForm.CancelButton.Enabled := not RuntimeBusy;
end;

procedure SetRuntimeStatus(const Text: String);
begin
  RuntimeStatus := Text;
  ApplyRuntimePageState;
end;

// A failed press: the page keeps its address and says to use it; the
// button stays off, so nothing repeats on its own.
procedure RuntimeFailed;
begin
  RemoveRunDir;
  RuntimeButtonEnabled := False;
  RuntimeStatus := CustomMessage('RuntimeFailed');
end;

// Runs the verified copy and acts on the outcome. After 1618 or 1602 the
// copy is kept for another press, which makes no second request.
procedure InstallVerifiedRuntime;
var
  ExitCode: Integer;
  Outcome: String;
begin
  SetRuntimeStatus(CustomMessage('RuntimeInstalling'));
  if not RunRuntimeInstaller(ExitCode) then begin
    Log('garim-runtime-install: not started, error ' + IntToStr(ExitCode));
    RuntimeFailed;
    Exit;
  end;
  Log('garim-runtime-install: exit ' + IntToStr(ExitCode));
  Outcome := RuntimeOutcome(ExitCode, RuntimeIsInstalled);
  if Outcome = 'again' then begin
    RuntimeButtonEnabled := True;
    RuntimeStatus := CustomMessage('RuntimeInstallerBusy');
  end else if Outcome = 'failed' then begin
    RemoveRunDirAfterInstaller;
    RuntimeFailed;
  end else begin
    RemoveRunDirAfterInstaller;
    if Outcome = 'done-restart' then
      RuntimeStatus := CustomMessage('RuntimeDoneRestart')
    else
      RuntimeStatus := CustomMessage('RuntimeDone');
  end;
end;

// The button. The only caller of DownloadRuntime. Whatever happens inside,
// the finally leaves the page usable: Next, Cancel and the close box work
// again.
procedure RuntimeButtonClick(Sender: TObject);
begin
  try
    try
      RuntimeBusy := True;
      RuntimeButtonEnabled := False;
      // A runtime installed meanwhile (by hand, or by another program)
      // needs no request.
      if RuntimeIsInstalled then begin
        RemoveRunDir;
        RuntimeStatus := CustomMessage('RuntimeDone');
      end else begin
        if not RunCopyVerified then begin
          SetRuntimeStatus(CustomMessage('RuntimeDownloading'));
          // Inno Setup compiles "and" to stop at the first False
          // (Compiler.ScriptCompiler.pas L478 at tag is-6_7_1).
          if DownloadRuntime and CopyIntoRunDir(ExpandConstant('{tmp}') + '\' + RuntimeFileName) then
            RunCopyVerified := RuntimeIsMicrosofts(RunDirFile);
        end;
        if RunCopyVerified then
          InstallVerifiedRuntime
        else
          RuntimeFailed;
      end;
    except
      Log('garim-runtime-install: stopped by an error in the script');
      RuntimeFailed;
    end;
  finally
    RuntimeBusy := False;
    ApplyRuntimePageState;
  end;
end;

// A label across the runtime page's width, its top at Top.
function NewPageLabel(Top: Integer; const Caption: String): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.AutoSize := False;
  Result.WordWrap := True;
  Result.Top := Top;
  Result.Width := RuntimePage.SurfaceWidth;
  Result.Caption := Caption;
  Result.Parent := RuntimePage.Surface;
  Result.AdjustHeight;
end;

// The page, from the top: the sentence, Microsoft's address, the button
// with its note, the status line. Before the Ready page, which this
// script disables, so its Next starts the installation.
procedure CreateRuntimePage;
var
  Sentence, Note: TNewStaticText;
  Address: TNewEdit;
begin
  RuntimePage := CreateCustomPage(DoesPage.ID, SetupMessage(msgWizardPreparing), '');
  DownloadPage := CreateDownloadPage(SetupMessage(msgWizardPreparing), '', nil);
  Sentence := NewPageLabel(0, CustomMessage('RuntimeMissingPage'));
  Address := NewAddressEdit(RuntimePage.Surface);
  Address.Top := Sentence.Top + Sentence.Height + ScaleY(8);
  Address.Width := RuntimePage.SurfaceWidth;
  RuntimeButton := TNewButton.Create(WizardForm);
  RuntimeButton.Parent := RuntimePage.Surface;
  RuntimeButton.Caption := CustomMessage('RuntimeDownloadButton');
  RuntimeButton.Top := Address.Top + Address.Height + ScaleY(16);
  RuntimeButton.Width := WizardForm.CalculateButtonWidth([RuntimeButton.Caption]);
  RuntimeButton.Height := WizardForm.NextButton.Height;
  RuntimeButton.OnClick := @RuntimeButtonClick;
  Note := NewPageLabel(RuntimeButton.Top + RuntimeButton.Height + ScaleY(8), CustomMessage('RuntimeDownloadNote'));
  RuntimeStatusLabel := NewPageLabel(Note.Top + Note.Height + ScaleY(16), '');
  RuntimeButtonEnabled := True;
  RuntimeStatus := '';
end;

// --- The page that says what Setup does ---

// What the page says: Garim's five sentences in their order, an empty
// line between, the privacy statement's address last on its own line.
function DoesText(const NewLine: String): String;
begin
  Result := CustomMessage('DoesFiles') + NewLine + NewLine +
    CustomMessage('DoesCamera') + NewLine + NewLine +
    CustomMessage('DoesRemove') + NewLine + NewLine +
    CustomMessage('DoesUpdate') + NewLine + NewLine +
    CustomMessage('DoesPrivacy') + NewLine +
    '{#PrivacyAddress}';
end;

// The page: one read-only memo over the whole surface. It wraps and has a
// vertical scroll bar, so a language whose sentences are longer loses
// nothing; the address can be selected and copied, and Setup opens no
// address. Read-only, WantReturns off and the button face's colour are
// what Inno Setup's own Ready memo has (Setup.WizardForm.dfm at tag
// is-6_7_1), so Enter still presses the wizard's button. The memo keeps
// its tab stop, as Inno's licence and memo pages keep theirs, so a
// keyboard can scroll it and a screen reader reads it. The anchors make it
// follow a resized window.
procedure CreateDoesPage;
var
  Memo: TNewMemo;
begin
  DoesPage := CreateCustomPage(wpWelcome, CustomMessage('DoesTitle'), CustomMessage('DoesSubtitle'));
  Memo := TNewMemo.Create(WizardForm);
  Memo.Parent := DoesPage.Surface;
  Memo.SetBounds(0, 0, DoesPage.SurfaceWidth, DoesPage.SurfaceHeight);
  Memo.Anchors := [akLeft, akTop, akRight, akBottom];
  Memo.ReadOnly := True;
  Memo.WordWrap := True;
  Memo.ScrollBars := ssVertical;
  Memo.WantReturns := False;
  Memo.Color := clBtnFace;
  Memo.Text := DoesText(#13#10);
end;

#ifdef TestHooks
// Test builds only: VerifyOnly (a path) makes Setup copy that file into a
// run directory as the button would, apply the rule there, log the run
// directory's path and rules, and, with RuntimeInstallerExitCode set, log
// what the page would do after that code; then remove the run directory
// and end without installing anything. Nothing is ever started. So CI
// applies the one rule, this script's, to real files.
procedure VerifyOnly(const Path: String);
var
  Sddl: String;
  Code: Cardinal;
begin
  if CopyIntoRunDir(Path) then begin
    Log('garim-test-run-dir-path: ' + RunDir);
    if SecurityDescriptorText(RunDir, Sddl) = 0 then
      Log('garim-test-run-dir-sddl: ' + Sddl);
    RuntimeIsMicrosofts(RunDirFile);
  end;
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\GarimTest', 'RuntimeInstallerExitCode', Code) then
    Log('garim-test-outcome: ' + RuntimeOutcome(Code, RuntimeIsInstalled));
  RemoveRunDir;
end;

// Test builds only: ClassIdCase0, ClassIdCase1, ... (texts) make Setup
// log what IsClassId says of each, by its number, and end; nothing
// is installed or removed.
procedure ClassIdCases(var Found: Boolean);
var
  N: Integer;
  CaseText: String;
begin
  N := 0;
  while RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'ClassIdCase' + IntToStr(N), CaseText) do begin
    if IsClassId(CaseText) then
      Log('garim-test-classid: ' + IntToStr(N) + ' yes')
    else
      Log('garim-test-classid: ' + IntToStr(N) + ' no');
    N := N + 1;
  end;
  Found := N > 0;
end;
#endif

// --- Events ---

function InitializeSetup: Boolean;
#ifdef TestHooks
var
  Sddl, Path: String;
  Found: Boolean;
#endif
begin
  UninstallKeyAtStart := RegKeyExists(HKLM64, UninstallKey);
  Result := True;
#ifdef TestHooks
  // Test builds only: {tmp}'s rules, which the tests hold to "the user
  // reads and executes, nothing more", and the rule run on a file.
  if SecurityDescriptorText(ExpandConstant('{tmp}'), Sddl) = 0 then
    Log('garim-test-tmp-sddl: ' + Sddl);
  if RegQueryStringValue(HKLM64, 'SOFTWARE\GarimTest', 'VerifyOnly', Path) then begin
    VerifyOnly(Path);
    Result := False;
  end;
  ClassIdCases(Found);
  if Found then
    Result := False;
#endif
end;

// The runtime page is offered once, decided here (RuntimePageWanted), only
// in a run with a window. PrepareToInstall asks again in every run, so no
// run installs Garim without the runtime.
procedure InitializeWizard;
begin
  CreateRuntimeControls;
#ifdef TestHooks
  // Test builds only: what the decision is, also in a silent run, which
  // never shows the page, so the tests can see it.
  if RuntimePageWanted then
    Log('garim-test-runtime-page: offered')
  else
    Log('garim-test-runtime-page: not-offered');
  // Test builds only: the length of what the page says, in this run's
  // language, also in a silent run, which has no page.
  Log('garim-test-does-page: ' + ActiveLanguage + ' ' + IntToStr(Length(DoesText('|'))));
#endif
  if WizardSilent then
    Exit;
  CreateDoesPage;
  if RuntimePageWanted then
    CreateRuntimePage;
end;

// Next on the runtime page: nothing while a press is under way; then
// Setup goes on only when the runtime check passes now (a runtime
// installed by hand while the page was open counts).
function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (RuntimePage = nil) or (CurPageID <> RuntimePage.ID) then
    Exit;
  if RuntimeBusy then begin
    Result := False;
    Exit;
  end;
  if RuntimeIsInstalled then
    RemoveRunDir
  else begin
    // While the button can be pressed it is offered; after a failed press
    // only the address is.
    if RuntimeButtonEnabled then
      SetRuntimeStatus(CustomMessage('RuntimeStillMissing'))
    else
      SetRuntimeStatus(CustomMessage('RuntimeStillMissingManual'));
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := Refusal(RefusalToken, False);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID <> wpPreparing then
    RefusalToken := '';
  if CurPageID = wpFinished then begin
    WizardForm.FinishedLabel.Caption := WizardForm.FinishedLabel.Caption + #13#10#13#10 +
      CustomMessage('FinishedOpenFromStart');
    WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel);
  end;
  if WizardSilent then
    Exit;
  // The last page before the installation says Install (Inno Setup's
  // help, DisableReadyPage); with the runtime page after it, this page
  // keeps Next.
  if (DoesPage <> nil) and (CurPageID = DoesPage.ID) and (RuntimePage = nil) then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
  ShowRuntimeAddress((CurPageID = wpPreparing) and (RefusalToken = 'runtime-missing'));
  ApplyRuntimePageState;
end;

// The file each registry view's filter should be, in this installation.
function WantedFilter(RootKey: Integer): String;
begin
  if RootKey = HKLM32 then
    Result := ExpandConstant('{app}\filters\garim-camera-x86.dll')
  else
    Result := ExpandConstant('{app}\filters\') + NativeFilter;
end;

// One registry view's registration against what was wanted: whether the
// class's server value is the wanted file (match), another (other) or
// missing (none), and whether the category entry exists. The path found is
// never returned: a developer's registration can name a user's directory.
function ServerState(RootKey: Integer; const Want: String): String;
var
  Server: String;
begin
  if not RegQueryStringValue(RootKey, ClassKey + '\InprocServer32', '', Server) then
    Result := 'none'
  else if CompareText(Server, Want) = 0 then
    Result := 'match'
  else
    Result := 'other';
end;

function ViewRegistration(RootKey: Integer; const Want: String; var Matched: Boolean): String;
var
  Category: Boolean;
begin
  Category := RegKeyExists(RootKey, CategoryEntry);
  Result := ServerState(RootKey, Want);
  Matched := (Result = 'match') and Category;
  if Category then
    Result := 'server ' + Result + ', category entry present'
  else
    Result := 'server ' + Result + ', category entry missing';
end;

// For CreateUninstallRegKey: Setup evaluates it after the filters were
// registered and before the installation can no longer be rolled back, so
// a registration that reported success and wrote nothing fails the install.
function RegistrationReadBack: Boolean;
var
  View32, View64: String;
  Matched32, Matched64: Boolean;
begin
  View32 := ViewRegistration(HKLM32, WantedFilter(HKLM32), Matched32);
  View64 := ViewRegistration(HKLM64, WantedFilter(HKLM64), Matched64);
  if not Matched32 or not Matched64 then begin
    Log('garim-readback: 32-bit view ' + View32 + '; 64-bit view ' + View64);
    RaiseException('garim-readback: Garim Camera was not registered as expected');
  end;
  Result := True;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    CopyStarted := True;
  if CurStep = ssPostInstall then
    InstallDone := True;
end;

// Removes one view's class key and category entry unless its server value
// names a file other than this installation's: another registration (a
// developer's, made with scripts\register.ps1) is not this run's to remove.
procedure RemoveOwnCameraKeys(RootKey: Integer; const View: String);
var
  State: String;
begin
  State := ServerState(RootKey, WantedFilter(RootKey));
  Log('garim: ' + View + ' view after the failed first install: server ' + State);
  if State = 'other' then
    Exit;
  // DeleteCameraKeys reads the id again and deletes what it checked.
  DeleteCameraKeys(RootKey);
end;

// In the update mode, once Garim was asked to close: starts Garim again
// with what happened, installed, held-by-garim (the last probe refused
// and Garim's own process is among the holders it found in the user's
// session: a capture process that has not ended, or a Garim a reader
// started meanwhile; ADR-0029's amendment of 2026-12-29; HolderSentence
// looks for Garim before any other name, and another program may hold a
// file too), in-use (the last probe refused without Garim among them) or
// failed (anything else: Garim did not end in time, the copy or the
// registration failed, or the run was cancelled), so the user is told.
// CopyStarted is no sign of an install: it is set when the copy begins.
// The start goes through Inno Setup's non-elevated first process, which
// the mode requires (HasFirstProcess), so Garim runs at the level of
// whoever started Setup, never elevated by it (ADR-0027). Visual Studio
// Code's Inno Setup script starts Code again as the original user after
// an install, from a postinstall entry (build/win32/code.iss L126 at
// 281d13b). The start from DeinitializeSetup after an install and after
// a refusal was measured (Windows 11 ARM64, Inno Setup 6.7.1,
// 2026-12-21): ExecAsOriginalUser there, in a Setup that had started
// itself again elevated, started the program at medium integrity. By Inno
// Setup's help the call may raise when the first process has gone: then,
// as when it fails, nothing is started.
procedure StartGarimAfterUpdate;
var
  Token: String;
  Started: Boolean;
  Code: Integer;
begin
  if InstallDone then
    Token := 'installed'
  else if UpdateHeldByGarim then
    Token := 'held-by-garim'
  else if UpdateLastProbeHeld then
    Token := 'in-use'
  else
    Token := 'failed';
#ifdef TestHooks
  Log('garim-test-start: ' + Token);
#endif
  try
    Started := ExecAsOriginalUser(GuardedDir + '\' + HostFile, UpdateOutcomeArgument + Token, GuardedDir, SW_SHOWNORMAL,
      ewNoWait, Code);
  except
    Started := False;
  end;
  if not Started then
    Log('garim-update: start-failed');
end;

// A first install that reached the copy and did not finish leaves no
// camera registered. Inno Setup's rollback unregisters the filters this
// run registered (at tag is-6_7_1: Setup.Install.pas calls
// UninstLog.PerformUninstall(False, nil); its step 2 in
// Setup.UninstallLog.pas runs LoggedUnregisterServer for every file entry
// marked as a registered server that did not exist before the run). This
// removal makes sure no key of this installation is left when that
// unregistration could not run or did not remove everything (a filter that
// no longer loads, for example). A view whose keys name another file keeps
// them. An upgrade and a refused run touch no key.
procedure DeinitializeSetup;
begin
  // Also after Cancel or the close box.
  RemoveRunDirAtEnd;
  if CopyStarted and not UninstallKeyAtStart and not RegKeyExists(HKLM64, UninstallKey) then begin
    RemoveOwnCameraKeys(HKLM32, '32-bit');
    RemoveOwnCameraKeys(HKLM64, '64-bit');
  end;
  if UpdateMode and UpdateAsked then
    StartGarimAfterUpdate;
end;

// The uninstaller refuses as Setup does, before its confirmation and
// before anything is removed (at tag is-6_7_1, Setup.Uninstall.pas
// L685-692: False aborts; L44, L183-187 and L260: the exit code starts at
// 1 and becomes 0 only once the removal has run). A silent uninstall (/SILENT
// or /VERYSILENT, Setup.Uninstall.pas L663) shows no box; Windows'
// "Uninstall" runs it with a window, so the user sees the sentence there.
function InitializeUninstall: Boolean;
var
  Sentence, Holders: String;
begin
  Result := not AnyHeld(0);
  if Result then
    Exit;
  Log('garim-refusal: in-use');
  Sentence := HolderSentence(Holders);
  Log('garim-holders: ' + Holders);
  if not UninstallSilent then
    SuppressibleMsgBox(Sentence, mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  // Inno Setup only logs a failed unregistration.
  RemoveCameraKeys;
  if not UninstallSilent then
    MsgBox(CustomMessage('SettingsLeft'), mbInformation, MB_OK);
end;
