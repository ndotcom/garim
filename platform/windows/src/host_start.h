// SPDX-License-Identifier: GPL-3.0-or-later
//
// The step by which the filter would start the host (ADR-0012 item 2,
// ADR-0021 "Starting the host"): once per streaming run that finds no
// readers table, as a detached process. The creation of the process would
// run off the streaming thread, as a thread-pool work item, and never in a
// COM call. The decision would run on the streaming thread, once per run
// and only after the pacing gap allowed it: the token's facts (the shell
// window's process among them; the first such read loads user32 on that
// thread and makes it a GUI thread), one registry read, the module's own
// path and one allocation of the request.
//
// What decides, in order: one start per kStartGapMs per process (one word
// shared by every filter of the process, as launchd spawns a job at most
// once per ThrottleInterval, 10 s, launchd.plist(5)); then the consumer's
// own token, row by row (first_refusal); then the host's path: only when
// this module sits in <Program Files>\Garim\filters, the host
// <Program Files>\Garim\garim-app.exe, where Program Files is Windows'
// REG_SZ value ProgramFilesDir under HKLM in the 64-bit view and the names
// are the generated header's, on a fixed local disk (ADR-0021, "Where the
// host is"). A refusal starts nothing and the placeholder says "Garim is
// not running".
//
// No product code calls this step until every condition in ADR-0019's list
// ("Note, 2026-12-02": the call is added only once ALL of these hold) is
// met; with no value of Garim's to write, that call is the switch: every
// installation would start the host from the moment it exists.
// The call is absent, not behind a build option or a run-time switch: a
// run-time switch is something outside the build that can turn a start
// on, and an option nobody builds with would be code no compiler checks.
// The step is merged with its tests ahead of its caller, as LLVM's
// policy lets secondary changes land ahead of the major change they
// prepare (llvm/docs/DeveloperPolicy.md, "Incremental Development",
// L566-613 at 3c6d1fb1; that sentence at L590-593), against the Linux
// kernel's advice to make new code active at once
// (Documentation/process/5.Posting.rst L123-129 at b83b037f). LLVM's own
// default for a new pass not yet active is a flag that is off by default
// (the same file, L1080-1095); that is the build option or switch not
// taken here, for the reason above.
//
// Every target is a parameter (registry root, key, the facts, the drive
// type, the submitter), so the tests call the same code a caller would.
#pragma once

#include <windows.h>

#include <atomic>
#include <cstddef>
#include <cstdint>

namespace garim {

// One start per this many milliseconds per process. A stamp cannot be
// replaced inside its start-up allowance while this is at least
// kStartAllowanceMs; the placeholder's rules (frame_reader) lean on it, and
// frame_source.h asserts it.
inline constexpr uint64_t kStartGapMs = 10000;

// Why nothing is started. Order of the enumerators = order of the checks.
enum class Refusal {
  None,
  SessionZero,
  BelowMedium,
  AppContainer,
  OtherUser,
  Elevated,
  Restricted,
  Virtualized,
  NoPath,
};

// One reader per fact; each returns false when the fact cannot be read (a
// refusal by that row). The product's readers read the process token; tests
// pass fakes that count calls.
struct FactSource {
  void *context;
  bool (*session)(void *, DWORD &id);
  bool (*integrity)(void *, DWORD &rid);
  bool (*app_container)(void *, bool &yes);
  bool (*session_user)(void *, bool &same);
  bool (*elevation)(void *, TOKEN_ELEVATION_TYPE &type);
  bool (*restricted)(void *, bool &yes);
  bool (*virtualized)(void *, bool &yes);
};

// The first refusing row, reading no fact after it. None: all passed.
// Rows: session 0; integrity below medium; an AppContainer; a user who is
// not the session's (the shell's) user; TokenElevationTypeFull (a split
// token's elevated half; with UAC off the type is Default and is not
// refused, as Firefox tells the two apart,
// browser/app/winlauncher/LaunchUnelevated.cpp L214-235 @124a6f50); a
// restricted token; virtualization enabled (such a process reads a registry
// value it planted itself ahead of HKLM's, and a legacy 32-bit one may read
// files under its own VirtualStore in place of those under Program Files,
// the place whose writers keep the started file the installation's).
Refusal first_refusal(const FactSource &facts) noexcept;

// The product's readers over `token` (TOKEN_QUERY) and `session` (the
// token's session; a null token fails every reader).
struct TokenFacts {
  HANDLE token;
  DWORD session;
};
FactSource token_fact_source(TokenFacts &facts) noexcept;

// True when the shell window's process runs as `token`'s user. Any failure,
// no user32, and no shell window: false. The shell's process stands for the
// session's user as in Chromium base/win/elevation_util.cc L60-89 @ee172d13
// and Firefox browser/app/winlauncher/LaunchUnelevated.cpp L120-125
// @124a6f50. GetShellWindow makes the calling thread a GUI thread.
bool session_user_is(HANDLE token) noexcept;

// One start per `gap_ticks`: true, storing max(now, 1) into `last`, when
// `last` is 0 or `now - last >= gap_ticks`. A `last` later than `now`
// (another thread read the clock after this one) is inside the gap: false.
// Compare-and-swap; a lost race is false.
bool may_start(uint64_t now, uint64_t gap_ticks,
               std::atomic<uint64_t> &last) noexcept;

inline constexpr size_t kLineChars = 32767; // lpCommandLine, with its NUL

// Everything a start needs, on the heap (about 200 KB), made once per
// decided start and freed by whoever ends it.
struct StartRequest {
  wchar_t path[kLineChars];
  wchar_t line[kLineChars];      // "<path>" --started-by-camera
  wchar_t directory[kLineChars]; // the path's directory
  uint64_t stamp = 0;            // what the decision wrote
  std::atomic<uint64_t> *under_way = nullptr;
};

// The product's names (product_target(): HKLM,
// SOFTWARE\Microsoft\Windows\CurrentVersion, ProgramFilesDir and the
// generated header's names): where Windows keeps Program Files (root, key
// and value), and the three names of the installed layout
// <Program Files>\<directory>\<file> and
// <Program Files>\<directory>\<filters>\<the filter>, none of the three
// empty.
struct ProductTarget {
  HKEY root;
  const wchar_t *key;
  const wchar_t *value;
  const wchar_t *directory_name;
  const wchar_t *filters_name;
  const wchar_t *file_name;
};

// The text rule. `path` (of `chars` characters) holds the Program Files text
// on entry: one trailing backslash is taken off; then it must be `X:\`
// (an ASCII letter) followed by at least one character, with no `/`, no
// doubled backslash and no component `.` or `..`, and the host's path must
// fit `chars`. `module_path` must then be exactly that text, `\`,
// directory, `\`, filters, `\` and a file part that is not empty, not `.`
// or `..` and holds none of `\ / :`; everything up to the file part is
// compared ignoring case (CompareStringOrdinal) and nothing else, so a
// module path spelled otherwise than the Program Files text (`\\?\`, an
// 8.3 name where the text has the long one) is refused; a `~` is not
// refused by itself, since Windows' text may be a short name. On true `path`
// holds <Program Files>\<directory>\<file>, built from the Program Files
// text and never from the module's path; on false it holds nothing the
// caller may use.
bool host_path_from(const wchar_t *module_path, const ProductTarget &names,
                    wchar_t *path, size_t chars) noexcept;

// REG_SZ only, from `key` opened in the 64-bit view, into request.path.
// False: missing, another type (REG_EXPAND_SZ too), or longer than the
// buffer. A value stored without its terminator is read terminated.
bool read_machine_text(HKEY root, const wchar_t *key, const wchar_t *value,
                       StartRequest &request) noexcept;

// The full path of the module that holds this code (module_instance(): the
// filter's DLL; the executable when the code is linked into one), into
// `buffer` of `chars` characters. No reference to the module is taken.
// False: the call failed, or the result fills the buffer (Windows then
// truncates it and says nothing else).
bool own_module_path(wchar_t *buffer, DWORD chars) noexcept;

// The whole read of the product's path: Windows' Program Files text
// (read_machine_text with the target's root, key and value) into
// request.path, the module's own path into request.line (as scratch),
// host_path_from with the target's names, then build_command_line with the
// target's file name and `is_fixed`. False at the first step that fails.
bool read_installed_host(const ProductTarget &target,
                         bool (*is_fixed)(const wchar_t *root),
                         StartRequest &request) noexcept;

// The product's drive lookup: GetDriveTypeW of `root` (`X:\`) is
// DRIVE_FIXED.
bool drive_is_fixed(const wchar_t *root) noexcept;

// Fills line and directory from path. False: the path is not `X:\...` (a
// letter, a colon, a backslash; so nothing starting with `\\`: a share,
// `\\?\`, `\\.\`); a quote in it; a last component that is not `file_name`
// (ignoring case); `is_fixed` says the drive's root `X:\` is not a fixed
// disk (a mapped network drive or a removable one: a host on a share would
// make the consumer open a network connection, which Garim's no-network
// rule forbids; the path must name the same file for as long as the
// installation lasts, and a removable drive can go or change its letter
// while readers run); or the line with its NUL exceeds kLineChars. The
// check reads the path's text and the drive's type only: a link (a
// junction, a symbolic link) inside the path is not followed. Only an
// administrator writes under Program Files. The directory
// is the path up to its last backslash, keeping that backslash when what is
// left is the drive's root.
bool build_command_line(StartRequest &request, const wchar_t *file_name,
                        bool (*is_fixed)(const wchar_t *root)) noexcept;

// CreateProcessW: the path as the application and quoted in the line, no
// handle inherited, the environment of the filter's own token as a new
// logon would give it (CreateEnvironmentBlock, bInherit FALSE), the
// interactive desktop, a detached process with the default error mode and
// normal priority, asking to break away from the consumer's job and, if
// that alone is refused (ERROR_ACCESS_DENIED), once more without. `step`
// None: a process was created (its handles are closed at once; nothing is
// waited on). Otherwise the step that failed and its Win32 error.
enum class StartStep { None, Library, Token, Environment, Create };
struct StartResult {
  StartStep step;
  DWORD error;
};
StartResult start(StartRequest &request) noexcept;

// The work item's body: start(*request); on failure clears the word if it
// still holds the request's stamp; deletes the request.
void run_start(StartRequest *request) noexcept;

// Pins the module that contains this code and queues run_start on the
// thread pool. False (nothing pinned, nothing queued, request untouched):
// the pin or the submit failed.
bool submit_start(StartRequest *request) noexcept;

enum class StepOutcome { NotYet, Refused, Submitted, SubmitFailed };

struct StartDeps {
  FactSource facts;
  void *context;
  bool (*read_path)(void *, StartRequest &); // read + build_command_line
  bool (*submit)(void *, StartRequest *);
};

// The per-run step, once a run wants a start: pacing first, then the facts,
// then the path, then the stamp, then the submit. On Submitted `stamp` is
// what was written to `under_way`. Refused carries `reason`. A refusal and
// a failed submit have used the pacing gap.
StepOutcome start_step(uint64_t now, uint64_t gap_ticks,
                       std::atomic<uint64_t> &pacing,
                       std::atomic<uint64_t> &under_way, const StartDeps &deps,
                       uint64_t &stamp, Refusal &reason) noexcept;

// The product's dependencies: the process token, opened by the session row
// (so a step inside the pacing gap opens nothing), read_installed_host with
// product_target() and drive_is_fixed, submit_start, the module's two
// words.
ProductTarget product_target() noexcept;
StepOutcome product_start_step(uint64_t now, uint64_t gap_ticks,
                               uint64_t &stamp, Refusal &reason) noexcept;

} // namespace garim
