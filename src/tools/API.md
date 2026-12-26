# `hex_ide::tools` Integration Contract

Owned strictly by `src/tools.rs` and `src/tools/`. Uses only crates already listed in `D:\Dev\rust\hex\Cargo.toml` (`horizon-tooling`, `regex`, `serde`, `serde_json`, `std`), `#![forbid(unsafe_code)]`, Rust edition 2024. Zero new dependencies requested.

## Construction (cheap, side-effect-free)

```rust
pub struct Tools {
    pub catalog: ServerCatalog,
    pub lsp: LspManager,
    pub debug: DebugManager,
    pub tasks: TaskManager,
    pub output: OutputManager,
    // private: build_problems, workspace_root, workspace_roots
}
// impl Default for Tools — zero I/O, zero threads, zero process spawning
```

## App Host Hooks (`src/app.rs`)

- `Tools::new()` / `Tools::default()`
- `tools.set_workspace_roots(root: Option<PathBuf>, additional: Vec<PathBuf>)`
- `tools.discover_project(root: &Path) -> ProjectSummary` (read-only directory walk + PATH check; no execution)
- `tools.refresh_tasks(active_file: Option<&Path>, saved_workspace_dir: Option<&Path>) -> Vec<HexTask>`
- `tools.plan_default_task(group: &TaskGroup, active_file: Option<&Path>, powershell: bool) -> Result<Option<TaskPlan>, String>`
- `tools.on_document_edited(path: &Path, lines: Vec<String>, now_ms: u64)` (debounced 300ms sync)
- `tools.on_document_saved(path: &Path, text: Option<String>)`
- `tools.on_document_closed(path: &Path)`
- `tools.on_files_changed(changes: &[(PathBuf, horizon_tooling::FileChange)], now_ms: u64)` (1.5s reload debounce)
- `tools.poll(now_ms: u64) -> ToolsUpdate` (non-blocking; drains LSP & DAP events, updates output channels, emits `AppAction::OpenFileAt` on debug stop)
- `tools.ingest_build_output(channel: OutputChannelId, text: &str, stream: OutputStream, is_error: bool)` (appends to bounded channel + extracts rustc/msbuild/gcc/clang/python problems)
- `tools.clear_build_problems()`
- `tools.all_diagnostics() -> Vec<DiagnosticItem>` / `tools.diagnostic_counts() -> (usize, usize)`
- `tools.commands() -> Vec<CommandDescriptor>` (exact C# Hex shortcuts: `Ctrl+Shift+B`, `F5`, `Shift+F5`, `Ctrl+Shift+F5`, `F9`, `Ctrl+F9`, `F10`, `F11`, `Shift+F11`, `Ctrl+F10`, `Ctrl+Space`, `F12`, `Shift+F12`, `Shift+Alt+F`)
- `tools.dispatch_command(command_id: &str, location: Option<&DocumentLocation>) -> Vec<AppAction>`
- `tools.shutdown()` (no-op when idle)

## Direct Subsystem APIs

- **`tools.catalog` (`ServerCatalog`)**: 18 language servers from `language_servers.hor`, 10 prerequisite tool entries, 3 DAP adapters (`netcoredbg`, `debugpy`, `lldb-dap`), `for_path`, `for_language`, `set_command_override`, `to_server_registry`, `discover_project`, `locate_on_path`, `find_version`, `is_newer_version`, `same_version`, `pick_solution`, `root_satisfies_needs`.
- **`tools.lsp` (`LspManager`)**: explicit `start_for_document(&catalog, path, root, lines)` (never auto-spawned), `set_woken`, `flush_document`, `save_document`, `close_document`, `stop_server`, `stop_under`, `stop_all`, `running_servers`, `is_starting`, `server_label`, `diagnostics_for`, `diagnostics_as_items`, `error_warning_counts`, `complete(path, line, char, word_start, trigger)`, `hover`, `signature_help`, `definition`, `declaration`, `type_definition`, `implementation`, `references`, `document_symbols`, `workspace_symbols`, `folding_ranges`, `code_lenses`, `inlay_hints`, `document_highlights`, `prepare_rename`, `rename`, `format`, `format_range`, `format_on_type`, `code_actions`, `execute_command`, `pull_diagnostics_now`, `answer_question`, `answer_edit`, `poll`.
- **`tools.debug` (`DebugManager`)**: persistent `BreakpointSpec` (`toggle_breakpoint`, `set_breakpoint_enabled`, `set_breakpoint_condition`, `set_breakpoint_hit_condition`, `set_breakpoint_log_message`, `remove_breakpoint`, `clear_file_breakpoints`, `file_breakpoints`, `all_breakpoints`), `function_breakpoints`, `exception_filters`, `data_breakpoints`, `instruction_breakpoints`, `loaded_modules`, `watches` (`add_watch`, `remove_watch`, `clear_watches`, `refresh_watches`), explicit `launch`/`attach`/`restart`, `continue_or_pause`, `continue_execution`, `pause`, `step_over`, `step_in`, `step_out`, `run_to_cursor`, `stop`, `detach`, `select_thread`, `select_frame`, `request_threads`, `request_scopes`, `request_variables`, `evaluate`, `evaluate_console`, `set_variable`, `set_expression`, `refresh_modules`, `read_source`, `disassemble`, `read_memory`, `prepare_goto`, `active_location`, `copy_call_stack`, `poll`.
- **`tools.tasks` (`TaskManager`)**: `tasks_file_in`, `discover_files`, `tasks`, `read_file` (mtime-cached), `default_task`, `resolve_chain` (cycle-safe), `build_plan` (PowerShell/POSIX command line, never executes), `suggest_tasks`, `record_start`, `record_exit`, `last_exit`, `run_state`, `any_running`, plus `parse_tasks_hor`, `tasks_file_span`, `tasks_file_replace`.
- **`tools.output` (`OutputManager`)**: bounded ring-buffer channels (`Build`, `Tasks`, `LanguageServers`, `Debug`, `Custom`), `append`, `append_line`, `clear`, `clear_all`, `active_channel`, `set_active_channel`, `total_revision`, plus `extract_problems`, `merge_diagnostics`, `count_diagnostics`.
- **Real `horizon_ui::Widget` views (`tools::views`)**:
  - `DebugPanel`: `new()` / `default()`, `sync_from_tools(&Tools)`, `apply_to_tools(&mut Tools) -> Vec<AppAction>`, `drain_actions() -> Vec<DebugViewAction>`, `drain_app_actions() -> Vec<AppAction>`, `is_debugging()`, `is_stopped()`. Toolbar (Continue/Pause, Step Over/In/Out dimmed when running, Restart, Stop, Hex toggle, Copy Call Stack), collapsible Threads, Call Stack (with external-code frame grouping), Variables (lazy scope/child expansion via `ToggleValue`), Watch list (remove), Breakpoints (enabled/disabled dot toggle, condition/log/hit badges, click-to-navigate, remove), Function Breakpoints.
  - `ProblemsPanel`: `new()` / `default()`, `sync_from_tools(&Tools)`, `set_diagnostics(Vec<DiagnosticItem>)`, `take_clear_requested() -> bool`, `drain_app_actions() -> Vec<AppAction>`, `counts() -> (usize, usize)`, `formatted_copy_text() -> String`. Severity filter toggles, Grouped-by-file vs Flat toggle, Copy, Clear, click-to-navigate (`AppAction::OpenFileAt`).
  - `OutputPanel`: `new()` / `default()`, `sync_from_tools(&Tools)`, `apply_to_tools(&mut Tools) -> Vec<AppAction>`, `drain_actions() -> Vec<OutputViewAction>`, `drain_app_actions() -> Vec<AppAction>`, `active_text() -> String`. Channel switcher tabs, Follow (auto-scroll) toggle, Copy, Clear, click `file:line:col` lines to navigate (`AppAction::OpenFileAt`).

## Wiring Note for App Owner

In `D:\Dev\rust\hex\src\lib.rs`, add `pub mod tools;`. No `Cargo.toml` changes are required. No builds were run by this author.

## Wave 1 additions: time travel, HIDL console and values, task picker, extended LSP

None of this was compiled or run (no cargo, no tests, no app launch were allowed while writing it).

### Time travel and fault fixing (`tools.debug`, HIDL sessions)
- `step_back()`, `reverse_continue()` (true when sent; `reverse_unavailable_reason()` says why not), `can_step_back()`, `is_hidl()`.
- `timeline()`, `timeline_view() -> &TimelineView`, `request_timeline(start, count)`, `jump_to_tick(tick)`. A stop in a HIDL session asks for the timeline by itself.
- `is_trapped()`, `trap()`, `stop_reason()`, `fix_and_resume(path, source)`, `fix_on_save(path, text)`, `patch_fault(expr)`, `abandon_entry()`, `extension_request(command, args)`, `last_fix()`, `last_fix_failure()`.
- `console()`, `console_mut()`, `submit_console(line, active_file) -> Vec<AppAction>` (a line is an expression; `:help`, `:back`, `:rewind`, `:timeline`, `:jump N`, `:fix [path]`, `:patch EXPR`, `:abandon`, `:watch EXPR`, `:values`, `:clear`).
- Breakpoint editing: `set_breakpoint_hit_condition_text(path, line, "5" | ">=5" | "%5")`, `set_all_breakpoints_enabled`, `remove_all_breakpoints`, `breakpoint_count`; watches: `edit_watch`, `evaluate_watch`; variables: `expand_variable`.
- `horizon_tooling`: `DebugSession::{step_back, reverse_continue, timeline, jump_to_tick, fix_and_resume, patch_fault, abandon_entry, extension_request}`, `DebugTimeline`, `DebugJump`, `DebugFix`, `parse_timeline/jump/fix`.

### Widgets (`tools::debug_ui`, `tools::task_picker`, `tools::views`)
All follow the `sync_from_tools(&Tools)` / `apply_to_tools(&mut Tools) -> Vec<AppAction>` pattern.
- `DebugToolbar` (floating; `is_visible()`, `take_drag()`): Continue/Pause F5, Over F10, Into F11, Out Shift+F11, Back Alt+F10, Rewind Alt+F5, Restart Ctrl+Shift+F5, Stop Shift+F5, Fix & resume on a fault.
- `TimelineBar` (`is_relevant()`): retained ticks, reload and divergence markers, drag to `jump_to_tick`.
- `DebugConsolePanel`: the REPL with history (Up/Down), Copy, Clear.
- `HidlValuesPanel` (`ValuesViewAction`): the values tree (changed values marked), Refresh, Copy. Fed by `tools.hidl_values`.
- `TaskPickerPanel` / `TaskPicker`: Build/Test/Run/Watch/Other sections, filter, last state, runs `tasks.run:<tab id>`.
- `DebugPanel` additions: Back/Rev buttons, fault row with Fix & resume / Patch / Abandon, timeline row, `+` on Watch, click a watch to edit, shift-click a variable to set it, selected breakpoint edit bar (Condition / Hit count / Log), Enable all / Disable all / Remove all.
- `views::apply_debug_actions(tools, actions, &mut app_out)` runs any `DebugViewAction`.

### Problems (`tools::problems`)
`read_build_problems(output, exit_code, built_file, base_dir)` adds CMake, linker (`lld-link`/`ld.lld` with `>>> referenced by`), .NET SDK (`global.json`) and HIDL (`path:line:col: V001 ...`) matchers to `extract_problems`, with `code_after`, `code_of`, `said_live`, `dedupe`. `Tools::ingest_build_output` uses it; `Tools::ingest_build_finished(output, exit_code, built_file)` is for the end of a run. `Tools::on_document_saved` forgets the build problems of the saved file.

### Extended LSP
- `horizon_tooling::lsp_extras`: `DocumentColorRequest`, `ColorPresentationRequest`, `DocumentLinkRequest`, `DocumentLinkResolveRequest`, `InlineValueRequest`, `LiveValuesRequest` (`hidl/liveValues`), `HidlCapabilitiesRequest`, `is_no_session`.
- `Tools::{request_document_colors, request_color_presentations, request_document_links, resolve_document_link, request_inline_values, request_inline_values_at_stop, hidl_live_values, hidl_capabilities_request, request_semantic_tokens, resolve_completion_item, resolve_code_action_item, resolve_code_lens_item}`; `LspManager::{server_offers, semantic_tokens, resolve_completion, resolve_code_action, resolve_code_lens}`; new `LspRequestKind::{SemanticTokens, ResolveCompletion, ResolveCodeAction, ResolveCodeLens}`.
- `Tools::note_extension_event(&ExtensionEvent) -> Option<LspExtra>` turns a result into `LspExtra::{Colors, ColorPresentations, Links, LinkResolved, InlineValues, LiveValues, Capabilities}` and keeps `tools.hidl_values` current (no session attached marks it unavailable instead of failing).
- Inlay hints, code lenses and `codeAction/resolve` already existed in `horizon-tooling`; the resolve calls are now reachable through `Tools`.

### New command ids
`debug.step_back` (Alt+F10), `debug.reverse_continue` (Alt+F5), `debug.timeline`, `debug.fix_and_resume`, `debug.abandon_entry`, `debug.patch_fault[:EXPR]`, `debug.jump_to_tick:N`, `debug.add_watch[:EXPR]`, `debug.clear_watches`, `debug.enable_all_breakpoints`, `debug.disable_all_breakpoints`, `debug.remove_all_breakpoints`, `debug.show_console`, `hidl.values`, `hidl.console`, `hidl.live_values`, `hidl.capabilities`, `lsp.document_colors`, `lsp.document_links`, `lsp.semantic_tokens`, `lsp.inline_values`, `tasks.run_test_task`, `tasks.run_watch_task`, `tasks.run:<tab id>`.
