# Google Drive 同步設定指南

AwayEZNotepad 使用 **OAuth 2.0 Authorization Code + PKCE + loopback redirect**（Google 稱為 "Installed / Desktop app" 流程），透過系統瀏覽器登入。程式本身不會看到 Google 密碼，也不使用 API Key 存取私人資料，不需要任何自建伺服器。

要讓「使用 Google 登入」可以使用，需要一個 **Desktop app 類型的 OAuth Client ID**。這是一次性的人工設定，以下步驟依照 Google 官方文件（2026 年 10 月確認）：

- OAuth for desktop apps：<https://developers.google.com/identity/protocols/oauth2/native-app>
- Drive scopes：<https://developers.google.com/workspace/drive/api/guides/api-specific-auth>

> Google Cloud Console 的選單名稱偶爾會調整（例如「OAuth consent screen」目前位於 **Google Auth Platform**）。若畫面與下文略有不同，請以相同概念對應。

---

## 1. 建立 Google Cloud 專案

1. 開啟 <https://console.cloud.google.com/> 並登入。
2. 上方專案選單 → **New Project** → 名稱例如 `AwayEZNotepad` → Create。

## 2. 啟用 Google Drive API

1. **APIs & Services → Library**。
2. 搜尋 **Google Drive API** → **Enable**。

## 3. 設定 OAuth 同意畫面（Google Auth Platform）

1. **APIs & Services → OAuth consent screen**（或 **Google Auth Platform → Branding / Audience / Data Access**）。
2. **App information**：App name `AwayEZNotepad`、User support email、Developer contact email。
3. **Audience**：一般 Gmail 帳號選 **External**；Google Workspace 組織內部使用可選 **Internal**（只有該組織成員可登入，且不需驗證）。
4. **Data Access / Scopes** → Add scope：`https://www.googleapis.com/auth/drive.file`
   - `drive.file` 是**非敏感（non-sensitive）**範圍，Google 建議優先使用。AwayEZNotepad 只需要它。
   - 不需要 `openid`、`email`：帳號 email 透過 Drive `about.get` 取得。
5. **Test users**（Publishing status = Testing 時）：加入要使用同步的 Google 帳號（最多 100 個）。

## 4. 建立 Desktop OAuth Client

1. **APIs & Services → Credentials → Create Credentials → OAuth client ID**（或 **Google Auth Platform → Clients → Create client**）。
2. Application type：**Desktop app**，名稱 `AwayEZNotepad Desktop`。
3. 建立後取得 **Client ID**（`xxxx.apps.googleusercontent.com`）與 **Client secret**。

> Desktop app 不需要（也不能）設定 redirect URI。Google 允許 Desktop client 使用 `http://127.0.0.1:<任意埠>`，AwayEZNotepad 每次登入會開一個隨機埠接收回呼。

### 關於 Client Secret

Desktop app 的 client secret **不是真正的秘密**：它會隨每份程式散佈，任何人都能從執行檔取出。Google 文件也說明 installed app 無法保密 secret。安全性來自：

- **PKCE（S256）**：攔截到授權碼也無法換 token。
- **state 驗證**：防 CSRF。
- **Loopback redirect** 只綁定 `127.0.0.1`。
- **refresh token 存放在 OS 憑證庫**，不在設定檔中。

因此把 Client ID / secret 編進執行檔是可接受且常見的作法，但請不要把它們 commit 到公開的 Git（避免他人以你的專案名義使用配額）。

## 5. 設定 AwayEZNotepad 的 Client ID

三種方式擇一（優先序由上到下）：

**A. 設定畫面（最簡單）**：設定 → 雲端同步 → Advanced / 進階 → 填入 OAuth Client ID 與 Client Secret → 確定。
（會存在 `config.toml`。這兩個值不是使用者 token，不屬於機密。）

**B. 建置時內嵌（發布版本建議）**：

```bash
# Windows PowerShell
$env:AWEZ_GOOGLE_CLIENT_ID="xxxx.apps.googleusercontent.com"
$env:AWEZ_GOOGLE_CLIENT_SECRET="GOCSPX-..."
cargo build --release

# macOS / Linux
AWEZ_GOOGLE_CLIENT_ID=xxxx.apps.googleusercontent.com \
AWEZ_GOOGLE_CLIENT_SECRET=GOCSPX-... cargo build --release
```

GitHub Actions：在 repo **Settings → Secrets and variables → Actions** 新增 `AWEZ_GOOGLE_CLIENT_ID`、`AWEZ_GOOGLE_CLIENT_SECRET`，`build.yml` 會自動帶入。

**C. 執行時環境變數**：啟動前設定同名環境變數。

設定完成後，右上角同步狀態 → **使用 Google 登入**。瀏覽器會開啟 Google 登入頁 → 選帳號 → 同意存取 → 頁面顯示「登入完成」→ 回到 AwayEZNotepad，狀態變成「已連線 Google Drive」並開始同步。

> 同意畫面上請保持 Google Drive 權限為勾選。若取消勾選（Google 的細部同意功能），AwayEZNotepad 會顯示「未授與 Google Drive 權限」並要求重新登入。

## 6. 測試模式與正式發布的差異

| | Testing（測試中） | In production（正式） |
|---|---|---|
| 可登入的帳號 | 只有 Test users（最多 100） | 所有 Google 帳號 |
| 未驗證警告畫面 | 顯示 "Google hasn't verified this app"（可按「繼續」） | 非敏感範圍經基本驗證後不顯示 |
| Refresh token 有效期 | **External + Testing 狀態下，refresh token 約 7 天後失效**（Google 對測試中 App 的限制）。之後 AwayEZNotepad 會顯示「需要重新登入」，本機筆記不受影響 | 直到使用者撤銷、長期未使用（約 6 個月）、或超過數量上限 |
| 需要的審查 | 無 | `drive.file`：基本驗證（品牌、隱私權政策網址、網域驗證）。若改用 `drive` 全權限：受限範圍審查＋可能的安全評估 |

個人或家人使用：維持 Testing 並把帳號加入 Test users 即可，代價是每 7 天重新登入一次。
不想每週登入：發布為 In production（`drive.file` 只需基本驗證；未驗證前最多 100 個使用者會看到警告畫面但仍可使用）。
Workspace 組織內使用：選 Internal，不需驗證且沒有 7 天限制。

## 7. Token 有效期與限制

- Access token 約 1 小時，AwayEZNotepad 會在到期前 60 秒或收到 401 時自動用 refresh token 換新。
- Refresh token 失效的情況：使用者撤銷、密碼變更（含 Gmail scope 時）、測試模式 7 天、6 個月未使用、同一帳號同一 client 的 refresh token 數量超過上限（較舊的會失效）。AwayEZNotepad 會顯示「需要重新登入」。
- 登出時可選擇「同時撤銷授權」（呼叫 `https://oauth2.googleapis.com/revoke`）。也可在 <https://myaccount.google.com/permissions> 手動移除。
- Token 存放：Windows Credential Manager / macOS Keychain / Linux Secret Service（GNOME Keyring、KWallet）。Linux 若沒有 Secret Service，登入只在本次執行有效，App 會提示。

## 8. API 配額與費用

- Google Drive API **免費**，沒有按次計費。
- 預設配額（可在 Console → APIs & Services → Drive API → Quotas 查看，以實際顯示為準）：每專案每分鐘約 12,000 次查詢、每使用者每分鐘約 12,000 次查詢；另有每日上傳量上限（每使用者 750 GB/日）。
- AwayEZNotepad 的用量：每次定期檢查 1–2 個請求（`changes.list`），每個變更的檔案 1–3 個請求，遠低於配額。超出時會收到 429/403 rate limit，AwayEZNotepad 會自動指數退避。
- 筆記會佔用使用者自己的 Google 帳號儲存空間（15 GB 免費額度共用）。
- 不需要 Google Cloud 付費帳戶或信用卡。

## 9. 疑難排解

| 現象 | 處理 |
|---|---|
| 登入按鈕無法按 | 尚未設定 Client ID（見第 5 節） |
| `access_denied` / 403 `org_internal` / 應用程式未驗證被擋 | 帳號未加入 Test users，或 Audience 設為 Internal 但用非組織帳號 |
| `redirect_uri_mismatch` | Client 類型不是 **Desktop app**（例如誤建成 Web application） |
| 每 7 天要重新登入 | 測試模式限制，見第 6 節 |
| 登入後狀態「需要重新登入」 | refresh token 失效，再登入一次即可 |
| 防火牆詢問 | 登入時會短暫監聽 `127.0.0.1` 隨機埠，只接受本機連線，可允許 |
| 換電腦後看不到筆記 | 必須使用**同一個 OAuth Client（同一 Cloud 專案）**與同一 Google 帳號；`drive.file` 只能看到該 App 建立的檔案 |
