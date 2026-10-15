# AwayEZNotepad 2.0 架構文件

## 1. 原始 C# WPF 版本分析（Phase 1）

來源：`https://github.com/awaysu/old-code/tree/main/awEZNotepad`（已完整讀取 `MainWindow.xaml`、`MainWindow.xaml.cs`、`App.*`、`AwayEZNotepad.csproj`、`Properties/*`）。

原始程式為 .NET Framework 4.8 WPF，單一視窗、約 830 行 code-behind，無其他模組。

### 1.1 原始資料儲存格式

| 項目 | 原始位置 / 格式 |
|---|---|
| 筆記 | 執行檔旁 `Notepad\` 資料夾，任意檔案（以 UTF-8 讀寫，`File.WriteAllText(..., Encoding.UTF8)` 會寫入 BOM） |
| Todo | 執行檔旁 `start.txt`（**不在** `Notepad\` 內），不存在時寫入 `Welcome!` |
| 備份 | 執行檔旁 `Backup\Notepad_yyyyMMdd_HHmmss.zip` |
| 設定 | `awEZNotepad.exe.config` 的 `appSettings`：`FONT_SIZE`、`SEARCH`（`|` 分隔的搜尋歷史）、`LANGUAGE`（`EN`/`CH`） |
| 相依性 | `System.Configuration.ConfigurationManager`、`System.IO.Compression` |

### 1.2 功能對照表

| C# 功能（實際行為） | Rust 2.0 | 說明 |
|---|---|---|
| 重複執行時顯示「程式重複執行」並結束 | ✅ | 改用 OS 檔案鎖（`Internal/instance.lock`），程式崩潰後鎖自動釋放 |
| 標題顯示版本 / 目前檔案 | ✅ | 另顯示未儲存標記 `•` |
| 啟動最大化 | ✅ | 首次啟動最大化，之後記住視窗大小位置 |
| 📂 檔案總管（開啟 Notepad 資料夾） | ✅ | 跨平台 `open`；右鍵「在檔案總管中顯示」可選取該檔 |
| 🔄 重新整理 | ✅ | 另加 F5；外部變更由檔案監控自動更新 |
| ➕ 新建（固定建在根目錄，名稱自動加 `.txt`，**會覆蓋同名檔**） | ✅ 改良 | 不再覆蓋；可在任一資料夾右鍵新建；新增「新資料夾」（原版沒有） |
| ✏ 編輯 / 💾 存檔 / ❌ 取消 | ✅ | 唯讀預設、存檔後回到唯讀（與原版相同）；原子寫入；Ctrl+E / Ctrl+S |
| 🔣 UTF8 編碼（重新以 UTF-8 載入，丟棄修改） | ✅ 合併 | 新版一律以 UTF-8 讀取（自動處理 BOM），此功能等同「取消」；非 UTF-8 檔會警告並避免靜默破壞 |
| ➖ / ═ 插入 32 個 `-` / `=` 於游標 | ✅ | 行為相同 |
| A▲/A▼ 字體 ±2，記住大小 | ✅ | 另有 Ctrl +/-、設定滑桿 |
| ↩ 自動換行切換 | ✅ | 記住設定 |
| 📦 備份 ZIP 並開啟資料夾 | ✅ 擴充 | 一鍵備份（同舊版），檔名 `notes_YYYYMMDD_HHMMSS.zip`；另有 📥「還原/匯入」：從備份還原（含預覽）、匯入舊版 |
| 🌐 中/En 切換並記住 | ✅ | |
| ℹ 關於 | ✅ | 顯示資料位置與隱私說明 |
| 📋 代辦事項（開啟 `start.txt`，啟動時載入） | ✅ | `start.txt` 移入 Notes 以便同步；啟動可選 Todo 或上次筆記 |
| 工具列按鈕：emoji 圖示在上、粗體藍字在下（70×60）；WPF 不支援彩色 emoji，實際顯示為單色藍色圖示 | ✅ | 相同 emoji（📂🔄➕✏💾❌➖═ A▲ A▼ ↩📦🌐ℹ📋📁📄🔍），以單色 Noto Emoji 字型（OFL）繪製，統一固定淡藍色 |
| 整體淡藍色系（清單/搜尋框 #EEF2F8、唯讀編輯區 #F7F9FC、藍色 #1272C0 文字） | ✅ | 淺色主題沿用相同配色；按鈕、滑過、選取為淡藍色 |
| 樹狀清單（資料夾在前、檔案在後，遞迴） | ✅ | 不分大小寫排序，略過隱藏/暫存檔；筆記清單有獨立外框，每筆以行線分隔 |
| 雙擊開啟檔案 | ✅ | 單擊即開啟（雙擊亦可） |
| 右鍵：更名 / 搬移至… / 刪除 | ✅ | 另加開啟、新增、在檔案總管中顯示 |
| 刪除需輸入固定密碼 `1234` 再確認 | ✅ 改良 | 改為可設定的保護：確認對話框（預設）/ 輸入名稱 / 不確認；刪除進資源回收筒 |
| 搜尋關鍵字下拉 + 歷史 | ✅ | 去重、最多 30 筆、可清除；搜尋面板可隱藏（»）|
| 不分大小寫 | ✅ | |
| 搜尋目前檔案 / 全部檔案（背景執行、每 200 筆批次更新） | ✅ 改良 | 搜尋編輯器中的未存內容；可取消；跳過二進位檔；所有匹配（原版每行只找第一個） |
| 結果格式 `行 ; 欄 ; 路徑`，雙擊定位並選取 | ✅ | 顯示檔名、行:欄、上下文並高亮；欄改為字元（原版為 UTF-16 index） |
| 搜尋完成跳出 MessageBox | ⚙ 調整 | 改為面板訊息與狀態列提示（不打斷操作） |
| 狀態列顯示 `Line: n`，訊息 3 秒後清除 | ✅ | 另顯示欄、字元數、編碼、模式、字體大小 |

### 1.3 原版問題（新版已修正）

- 新建同名檔會覆蓋既有內容。
- 存檔非原子寫入，斷電可能截斷檔案。
- 資料寫在執行檔旁（Program Files 權限問題）。
- 固定刪除密碼並非安全機制。
- 設定寫入 exe.config 可能因權限失敗且被吞掉例外。

## 2. 新版整體架構

```text
┌──────────────────────── UI thread (egui / eframe) ────────────────────────┐
│ app.rs  ui/{toolbar,file_tree,editor,search,todo,dialogs,settings,        │
│             sync_status,conflicts,theme}.rs                                │
│   - 只做短暫的單檔本機操作（讀/存一個筆記、更名）                          │
│   - 掃描樹、搜尋、備份/還原、匯入 → 背景執行緒，結果經 channel 回傳        │
└───────┬───────────────────────────────┬───────────────────────────────────┘
        │ Command (mpsc)                │ SharedStatus (Arc<Mutex>)
┌───────▼───────────────────────────────┴──────┐   ┌─────────────────────────┐
│ sync/worker.rs  (獨立執行緒 + tokio runtime) │   │ notes/watcher.rs        │
│   排程：啟動/存檔後/定期/Sync Now/退避重試    │◄──│ notify + debounce       │
│   OAuth 登入、Token 管理                     │   └─────────────────────────┘
│ sync/engine.rs → planner.rs (純函式)         │
│              → local_scan.rs                 │
│              → database.rs (SQLite)          │
│              → google_drive/{client,files,   │
│                 changes,auth,token_store}    │
└──────────────────────────────────────────────┘
```

| 模組 | 職責 | 網路 |
|---|---|---|
| `notes/` | 路徑規則、原子寫入、樹、檔案操作、搜尋、監控 | 無 |
| `backup/`、`legacy/` | ZIP 備份還原、舊版匯入 | 無 |
| `config/`、`i18n.rs` | TOML 設定、平台目錄、中英文字串 | 無 |
| `sync/database.rs` | SQLite schema + migration | 無 |
| `sync/planner.rs` | 三方比對，輸出動作（可單元測試） | 無 |
| `sync/engine.rs` | 執行動作、前置條件檢查、冪等建立 | 透過 client |
| `sync/google_drive/` | Drive v3 + OAuth，唯一做網路 I/O 的地方 | 有 |
| `sync/worker.rs` | 背景排程與狀態回報 | 透過 engine |
| `ui/` | egui 介面 | 無（只送 Command） |

本機檔案的互斥：UI 與同步引擎共用 `FsLock`（`Arc<Mutex<()>>`），引擎只在「檢查前置條件 + 寫入」的瞬間持有，絕不跨越網路呼叫。

## 3. 技術選型與替換說明

| 需求建議 | 採用 | 說明 |
|---|---|---|
| egui + eframe | eframe 0.36（glow 後端） | glow 比 wgpu 小、相容舊顯卡；egui 0.36 的 App API 改為 `fn ui(&mut self, ui)` |
| Tokio | tokio（worker 內 current-thread runtime） | 同步引擎只有單一工作流，不需多執行緒 runtime |
| reqwest + rustls | reqwest 0.13 + rustls（aws-lc-rs）+ platform verifier | 使用 OS 憑證庫驗證 |
| rusqlite | rusqlite 0.40 `bundled` | 不依賴系統 SQLite |
| notify | notify 8（穩定版；9.x 仍為 RC） | |
| keyring | keyring 4（`v1` 相容 API） | Linux 使用純 Rust zbus Secret Service，不需 libdbus |
| zip / walkdir / rfd / chrono / serde / toml / anyhow / thiserror | 同建議 | rfd 使用 xdg-portal（Linux 不需 GTK） |
| 額外 | `read-fonts`（挑選繁體中文字面、檢查圖示字型；egui 已間接使用）、`directories`（平台目錄）、`sha2`/`md-5`（內容雜湊）、`uuid`（ID/PKCE 亂數）、`trash`（資源回收筒）、`similar`（衝突比較）、`open`（開啟瀏覽器/資料夾） | |
| 測試 | `axum`（假 Google Drive 伺服器）、`tempfile` | 僅 dev-dependency |

### 編輯器元件評估

egui `TextEdit` 支援：多行編輯、選取、復原（Ctrl+Z）、程式化設定游標/選取、捲動至指定位置、自訂 layouter（用於搜尋高亮與換行切換）。行號以 galley 的 row 資訊繪製（換行時行號仍正確）。
限制：每次文字變更會重新排版整份文件，數 MB 以上的檔案編輯會變慢（2 MB 以上會顯示提示）。目前 Rust 生態系沒有成熟且與 egui 整合的 rope-based 編輯器元件；筆記檔通常遠小於此，因此維持 `TextEdit`，並將此列為已知限制。

## 4. 資料位置

| 平台 | 資料根目錄（Notes / Backups / Internal） | 設定檔 |
|---|---|---|
| Windows | `%APPDATA%\AwayEZNotepad\` | `%APPDATA%\AwayEZNotepad\config.toml` |
| macOS | `~/Library/Application Support/AwayEZNotepad/` | 同左 `config.toml` |
| Linux | `$XDG_DATA_HOME/AwayEZNotepad`（預設 `~/.local/share/AwayEZNotepad`） | `$XDG_CONFIG_HOME/AwayEZNotepad/config.toml` |

- Notes 可在設定中改到任意資料夾（例如「文件」）。
- 環境變數 `AWEZ_DATA_DIR` 可整個改到別處（可攜版 / 測試）。
- `Internal/`：`sync.db`、`Trash/`（同步刪除的檔案）、`instance.lock`、`window_state.ron`。永不同步。
- Token 只在 OS 憑證庫，不在上述任何檔案。

詳細同步設計見 [SYNC_DESIGN.md](SYNC_DESIGN.md)。
