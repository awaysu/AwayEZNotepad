# AwayEZNotepad 2.0

簡單、快速、**本機優先**的跨平台筆記軟體，可選擇透過**你自己的 Google Drive** 在多台電腦間雙向同步。
以 Rust 重寫原本的 C# WPF 版 awEZNotepad，保留原有功能與操作習慣。

- 原生桌面程式（Rust + egui/eframe），不使用 Electron
- Windows / Linux / macOS（Apple Silicon、Intel）
- 不登入也能完整使用；登入 Google 後自動同步
- 離線可編輯，恢復網路後自動上傳
- 同時修改不會覆蓋：衝突時兩份都保留，並提供比較/合併介面
- 無自建伺服器；OAuth 2.0 + PKCE；最小權限 `drive.file`；token 存在 OS 憑證庫

## 功能

| 類別 | 內容 |
|---|---|
| 筆記管理 | 樹狀清單、新增筆記/資料夾、開啟、更名、搬移、刪除（資源回收筒）、在檔案總管中顯示、外部變更自動更新 |
| 編輯器 | UTF-8（保留 BOM）、唯讀/編輯模式、存檔/取消、原子寫入、行號、自動換行、字體縮放、插入 `----` / `====`、游標行欄、未儲存提示、搜尋高亮 |
| 搜尋 | 目前檔案 / 全部檔案、大小寫選項、背景執行可取消、點擊定位、搜尋歷史、使用未存內容、跳過二進位檔 |
| Todo | `start.txt` 代辦事項、啟動時開啟、可同步 |
| 備份 | ZIP 備份、預覽後還原（路徑穿越防護、還原前自動備份） |
| 舊版匯入 | 匯入 C# 版 `Notepad\`、`start.txt` 與設定，不覆蓋、不修改來源 |
| 介面 | 沿用舊版圖示按鈕、三欄可調寬、搜尋面板可隱藏、淺色/深色、中文/English、HiDPI、記住視窗與偏好 |
| 雲端同步 | Google Drive v3 雙向同步、增量變更（Changes API）、衝突處理、刪除保護、離線佇列、自動重試、同步狀態面板 |

## 下載

https://www.awaysu.cc/software/awayeznotepad

| 平台 | 檔案 |
|---|---|
| Windows 10/11 x64 | `AwayEZNotepad-Setup-v<版本>.exe`（安裝檔，不需系統管理員）或 `-windows-x64.zip`（可攜版） |
| macOS 11+（Apple Silicon / Intel） | `AwayEZNotepad-v<版本>-macOS-universal.dmg`（已簽章、公證） |
| Linux x86_64 | `.deb`（Ubuntu/Debian）、`.rpm`（Fedora/openSUSE）、`.tar.gz` |

![AwayEZNotepad](docs/images/main.png)

## 執行與建置

需要 Rust stable（1.89 以上）。

```bash
cargo run --release
cargo test
```

### 打包

| 平台 | 指令 | 產出（`dist/`） |
|---|---|---|
| Windows | `powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 [-NoSign]` | 安裝檔（Inno Setup 6）、可攜 zip |
| Linux | `scripts/package-linux.sh` | .deb、.rpm、.tar.gz |
| macOS | `AWEZ_SIGN_IDENTITY=... AWEZ_NOTARY_PROFILE=... scripts/package-macos.sh` | universal .app 與 DMG（不給簽章身分則 ad-hoc 簽章） |

### 平台相依

| 平台 | 建置需求 | 執行需求 |
|---|---|---|
| Windows 10/11 | Visual Studio Build Tools（MSVC） | 無 |
| macOS 11+ | Xcode Command Line Tools | 無 |
| Linux | `libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgl1-mesa-dev` | OpenGL、X11 或 Wayland；檔案對話框需 xdg-desktop-portal；記住登入需 Secret Service（GNOME Keyring / KWallet）；中文顯示需 Noto CJK 或文泉驛字型 |

### Google Drive 同步設定

同步需要一個 Desktop 類型的 Google OAuth Client ID（一次性設定，免費）。步驟見 **[docs/GOOGLE_DRIVE_SETUP.md](docs/GOOGLE_DRIVE_SETUP.md)**。
未設定時程式仍是完整的本機筆記軟體，「使用 Google 登入」按鈕會停用並顯示說明。

### GitHub Actions

`.github/workflows/build.yml`：fmt + clippy、Windows x86_64 / Linux x86_64 / macOS arm64 測試與 release 建置、macOS x86_64 交叉編譯；正式安裝檔由 `scripts/` 的打包腳本在建置機產生（含簽章、公證），CI 不發佈 Release。可在 repo secrets 設定 `AWEZ_GOOGLE_CLIENT_ID` / `AWEZ_GOOGLE_CLIENT_SECRET` 讓發布版本內建 Client ID。

## 資料位置

| 平台 | 位置 |
|---|---|
| Windows | `%APPDATA%\AwayEZNotepad\`（`Notes`、`Backups`、`Internal`、`config.toml`） |
| macOS | `~/Library/Application Support/AwayEZNotepad/` |
| Linux | `~/.local/share/AwayEZNotepad/`，設定在 `~/.config/AwayEZNotepad/config.toml` |

Notes 資料夾可在設定中改到任何位置。設定 `AWEZ_DATA_DIR` 環境變數可整個改用其他資料夾（可攜版）。

## 文件

- [使用手冊](docs/USER_GUIDE.md)
- [架構與原版功能對照](docs/ARCHITECTURE.md)
- [同步設計](docs/SYNC_DESIGN.md)
- [Google Drive / OAuth 設定](docs/GOOGLE_DRIVE_SETUP.md)
- [測試計畫與結果](docs/TEST_PLAN.md)

## 驗證狀態

2.0.0（2026-10-15）在三個平台實機建置並執行 94 個自動化測試（63 個單元測試＋31 個多裝置同步情境，使用假 Google Drive 伺服器），clippy 無警告：

| 平台 | 建置 / 測試 | 安裝檔 | 實際執行 |
|---|---|---|---|
| Windows 10 x86_64 | ✅ | Inno Setup 安裝檔（已簽章）＋可攜 zip：靜默安裝、啟動、移除（筆記保留）皆正常 | ✅ GUI 手動測試 |
| Ubuntu 24.04 x86_64 | ✅ | .deb（`apt` 相依解析正常）、.rpm、.tar.gz | ✅ 在 Xvfb 下啟動並操作設定視窗、截圖確認 |
| macOS 26 Apple Silicon | ✅ | universal DMG，Developer ID 簽章＋Apple 公證＋staple，Gatekeeper 通過 | ✅ arm64 啟動、建立資料、中文字型為蘋方-繁 |
| macOS Intel | ✅ 交叉編譯（universal 內含 x86_64） | 同上 | ❌ 未執行（建置機沒有 Rosetta、沒有 Intel Mac） |

- .rpm 只產生、未在 Fedora/openSUSE 上安裝測試。Linux 版需要 glibc 2.39 以上（Ubuntu 24.04、Debian 13、Fedora 40 以後）。
- **真實 Google 帳號同步**：OAuth 與 Drive API 依官方文件實作並以假伺服器完整測試，但**尚未以真實 Client ID 與帳號實際登入驗證**（需先完成 Cloud Console 設定）。

## 圖示授權

工具列與清單圖示以 Google 單色 [Noto Emoji](https://fonts.google.com/noto/specimen/Noto+Emoji) 字型繪製（與舊版按鈕相同的 emoji，統一為淡藍色），SIL Open Font License 1.1，授權見 `assets/fonts/OFL-NotoEmoji.txt`。

## 隱私

筆記只存在你的電腦與你授權的 Google Drive `AwayEZNotepad` 資料夾。沒有伺服器、沒有追蹤、不建立分享連結。
