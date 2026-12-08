; SPDX-License-Identifier: GPL-3.0-or-later
;
; Garim's setup program for Windows (Inno Setup 6.7). One per architecture:
; the x64 one installs the x86 and the x64 filter, the arm64 one the x86
; filter and the Arm64X one. scripts/package.ps1 stages the files and
; compiles this script with:
;   AppVersion        x.y.z (x.y.z-test with TestHooks)
;   Arch              x64 | arm64
;   StageDir          the staged installation
;   Clsid             Garim Camera's CLSID, with its braces
;   RuntimeMinMajor,
;   RuntimeMinMinor   the Microsoft C++ runtime version onnxruntime.dll needs
;   MessagesFile      the sentences, generated from i18n/*/installer.ftl
;   TestHooks         (test builds only) lets the tests redirect the runtime
;                     check to keys they plant and the Program Files check to
;                     a directory they made
; and names the output with ISCC's /F.
;
; What it does: installs into C:\Program Files\Garim and nowhere else,
; registers both filters through the regsvr32 of their architecture, reads
; both registry views back before the installation can no longer be rolled
; back, adds one Start-menu entry for every user, and starts no program.
; Before it writes anything it refuses, with exit code 7 and a line
; "garim-refusal: <token>" in the log the caller asked for: a directory other
; than the fixed one (dir), a directory, or one under it, that someone
; other than an administrator could have made or that is a junction or a
; link (acl), a missing or older Microsoft C++
; runtime (runtime-missing), and a version lower than the installed one
; (downgrade). No log is written unless /LOG is given.

#if VER < EncodeVer(6,7,1)
  #error Inno Setup 6.7.1 or later is required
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
#ifndef Clsid
  #error Clsid is not defined
#endif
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
; The registry value through which the camera would start Garim is not
; written until the app can be started that way (ADR-0019).
#ifdef WriteHostPath
  #error WriteHostPath is not built yet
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

[Setup]
AppId={{{#AppGuid}}
AppName=Garim
AppVersion={#AppVersion}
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
CreateUninstallRegKey=RegistrationReadBack
; A second Setup started while one runs asks to close the first (in a
; silent run with /SUPPRESSMSGBOXES it answers Cancel and exits with 1).
; Global\ covers Setups in other sessions.
SetupMutex=GarimSetup,Global\GarimSetup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

#include MessagesFile

[Messages]
; Inno Setup's own text (Default.isl and Languages\Korean.isl of 6.7.1),
; then Garim's sentence from the generated file. [Messages] takes no
; {cm:...} constant, so the sentence arrives as a preprocessor string.
en.ErrorRegSvr32Failed=RegSvr32 failed with exit code %1. {#RegistrationFailed_en}
ko.ErrorRegSvr32Failed=종료 코드 %1로 인해 RegSvr32가 실패했습니다. {#RegistrationFailed_ko}

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Excludes: "\filters\*"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#StageDir}\filters\garim-camera-x86.dll"; DestDir: "{app}\filters"; Flags: ignoreversion regserver 32bit
Source: "{#StageDir}\filters\{#NativeFilter}"; DestDir: "{app}\filters"; Flags: ignoreversion regserver 64bit

[Icons]
Name: "{commonprograms}\Garim"; Filename: "{app}\garim-app.exe"

[UninstallDelete]
; Left by a copy that was interrupted.
Type: files; Name: "{app}\*.tmp"
Type: files; Name: "{app}\filters\*.tmp"

[Code]
const
  UninstallKey = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1';
  ClassKey = 'SOFTWARE\Classes\CLSID\{#Clsid}';
  CategoryEntry = 'SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance\{#Clsid}';
  NativeFilter = '{#NativeFilter}';
  RuntimeMinMajor = {#RuntimeMinMajor};
  RuntimeMinMinor = {#RuntimeMinMinor};
  // Microsoft documents this key and its DWORD values Major and Minor
  // ("Redistribute Visual C++ files"); the subkey is the architecture.
  RuntimeKeyPrefix = 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes';
  RuntimeArch = '{#Arch}';
  // Microsoft's permalinks ("Latest supported Visual C++ Redistributable
  // downloads"). Setup shows the address; it opens no connection.
#if Arch == "arm64"
  RuntimeAddress = 'https://aka.ms/vc14/vc_redist.arm64.exe';
#else
  RuntimeAddress = 'https://aka.ms/vc14/vc_redist.x64.exe';
#endif
  TrustedInstallerSid = 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464';
  SE_FILE_OBJECT = 1;
  OWNER_SECURITY_INFORMATION = 1;
  DACL_SECURITY_INFORMATION = 4;
  SDDL_REVISION_1 = 1;
  INVALID_FILE_ATTRIBUTES = $FFFFFFFF;
  ReparsePointAttribute = $400;
  DirectoryAttribute = $10;

var
  // This run's refusal token, for the Preparing page; '' on every other page.
  RefusalToken: String;
  UninstallKeyAtStart: Boolean;
  CopyStarted: Boolean;
  RuntimeAddressEdit: TNewEdit;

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

function FixedDir: String;
begin
  Result := ExpandConstant('{commonpf64}\Garim');
end;

// Removes Garim Camera's class key and category entry from both registry
// views, whatever wrote them.
procedure RemoveCameraKeys;
begin
  RegDeleteKeyIncludingSubkeys(HKLM32, ClassKey);
  RegDeleteKeyIncludingSubkeys(HKLM32, CategoryEntry);
  RegDeleteKeyIncludingSubkeys(HKLM64, ClassKey);
  RegDeleteKeyIncludingSubkeys(HKLM64, CategoryEntry);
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

// --- Refusals ---

// The sentence and token of the first reason to install nothing, or ''.
// Each is logged as "garim-refusal: <token>" with details that name no
// user, path or program.
function Refusal(var Token: String): String;
var
  Problem, Found32, Found64, Installed: String;
  Qualifies32, Qualifies64: Boolean;
begin
  Token := '';
  Result := '';
  if CompareText(RemoveBackslashUnlessRoot(WizardDirValue), RemoveBackslashUnlessRoot(FixedDir)) <> 0 then begin
    Token := 'dir';
    Log('garim-refusal: dir (a directory other than the fixed one was given)');
    Result := CustomMessage('WrongDirectory');
    Exit;
  end;
  Problem := ProgramFilesProblem;
  if Problem = '' then
    Problem := TreeProblem(FixedDir, 'Garim');
  if Problem <> '' then begin
    Token := 'acl';
    Log('garim-refusal: acl (' + Problem + ')');
    Result := CustomMessage('DirectoryNotSafe');
    Exit;
  end;
  Qualifies32 := RuntimeQualifies(HKLM32, RuntimeKey, Found32);
  Qualifies64 := RuntimeQualifies(HKLM64, RuntimeKey, Found64);
  // No continuation line may begin with an opening bracket: Inno Setup
  // reads such a line as a section tag, in [Code] too.
  Log('garim-runtime: ' + IntToStr(RuntimeMinMajor) + '.' + IntToStr(RuntimeMinMinor) +
    ' required; 32-bit view ' + Found32 + ', 64-bit view ' + Found64);
  if not Qualifies32 and not Qualifies64 then begin
    Token := 'runtime-missing';
    Log('garim-refusal: runtime-missing');
    Result := CustomMessage('RuntimeMissing');
    Exit;
  end;
  if RegQueryStringValue(HKLM64, UninstallKey, 'DisplayVersion', Installed) and
     VersionIsHigher(Installed, '{#AppVersion}') then begin
    Token := 'downgrade';
    Log('garim-refusal: downgrade (installed ' + Installed + ', this is {#AppVersion})');
    Result := CustomMessage('Downgrade');
    Exit;
  end;
end;

// --- The Preparing page's address ---

// Made once, hidden; shown by CurPageChanged when this run's refusal is
// runtime-missing, so Back and Next never add a second one.
procedure CreateRuntimeControls;
begin
  RuntimeAddressEdit := TNewEdit.Create(WizardForm);
  RuntimeAddressEdit.Parent := WizardForm.PreparingPage;
  RuntimeAddressEdit.ReadOnly := True;
  RuntimeAddressEdit.Text := RuntimeAddress;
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

// --- Events ---

function InitializeSetup: Boolean;
begin
  UninstallKeyAtStart := RegKeyExists(HKLM64, UninstallKey);
  Result := True;
end;

procedure InitializeWizard;
begin
  CreateRuntimeControls;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := Refusal(RefusalToken);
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
  ShowRuntimeAddress((CurPageID = wpPreparing) and (RefusalToken = 'runtime-missing'));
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
  RegDeleteKeyIncludingSubkeys(RootKey, ClassKey);
  RegDeleteKeyIncludingSubkeys(RootKey, CategoryEntry);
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
  if CopyStarted and not UninstallKeyAtStart and not RegKeyExists(HKLM64, UninstallKey) then begin
    RemoveOwnCameraKeys(HKLM32, '32-bit');
    RemoveOwnCameraKeys(HKLM64, '64-bit');
  end;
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
