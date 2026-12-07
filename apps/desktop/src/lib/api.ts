// Rust 쪽(src-tauri/src/lib.rs) 명령과 알림을 부르는 자리.
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type Security = 'tls' | 'starttls';
export interface Endpoint { host: string; port: number; security: Security }

export type SyncState =
  | { state: 'connecting' | 'syncing' | 'idle' }
  | { state: 'error'; message: string };

export interface Account {
  id: number;
  label: string;
  email: string;
  displayName: string;
  username: string;
  imap: Endpoint;
  smtp: Endpoint;
  /** true면 이 계정의 메일은 외부 AI(Claude)로 보내지 않는다 */
  aiExternalDisabled: boolean;
  unread: number;
  sync: SyncState | null;
  /** Google 로그인으로 이은 계정 (앱 비밀번호가 아니라) */
  oauth: boolean;
}

/** 원격 알림(Slack·Telegram) 설정. 주소·토큰은 여기 없다(Keychain에만 있다). */
export interface RemoteSettings {
  slack: boolean;
  telegram: boolean;
  /** Telegram 대화방 번호 */
  chatId: string;
  /** 알릴 계정 */
  accounts: number[];
  quiet: boolean;
  /** "22:00" */
  quietFrom: string;
  quietTo: string;
  /** 알림에 담을 것 */
  parts: RemoteParts;
}
/** 알림에 담을 것. 기본은 계정 이름·보낸 사람·제목뿐이다. */
export interface RemoteParts {
  account: boolean;
  sender: boolean;
  subject: boolean;
  /** AI가 쓴 한 줄 요약 */
  summary: boolean;
  /** 본문 앞부분 */
  body: boolean;
  bodyChars: number;
  /** 첨부 파일의 이름·크기 */
  attachments: boolean;
}
export interface RemoteStatus extends RemoteSettings { slackSet: boolean; telegramSet: boolean }
export type RemoteChannel = 'slack' | 'telegram';

/** Slack 채팅으로 메일 찾기 */
export interface SlackChatSettings {
  enabled: boolean;
  /** 답해도 되는 사람의 Slack 멤버 ID (U…) */
  userId: string;
  /** 찾고 읽어도 되는 계정 */
  accounts: number[];
  /** "N번 읽어줘"에 본문을 답한다 */
  body: boolean;
}
export interface SlackChatStatus extends SlackChatSettings {
  botSet: boolean;
  appSet: boolean;
  /** 지금 연결 상태를 적은 글 */
  link: string;
  connected: boolean;
}

export interface GoogleClient { clientId: string; secretSet: boolean }

export interface McpStatus {
  enabled: boolean;
  /** 채팅 AI 쪽 설정에 적을 프로그램 자리 */
  program: string;
  pending: number;
  openAccounts: string[];
  closedAccounts: string[];
}

/** 채팅 AI 쪽에 이 앱이 이어져 있는지. */
export interface McpConnect {
  desktopFound: boolean;
  desktopConnected: boolean;
  /** 고치는 Claude 구성 파일 */
  desktopFile: string;
  codeFound: boolean;
  codeConnected: boolean;
}

/** 채팅 AI가 올린 요청. 승인해야만 실행된다. */
export interface McpRequest {
  id: number;
  kind: 'trash' | 'move' | 'mark' | 'send';
  accountId: number;
  account: string;
  summary: string;
  /** AI가 적은 까닭 */
  reason: string;
  state: 'pending' | 'done' | 'rejected' | 'failed';
  note: string;
  created: number;
  decided: number | null;
  mails: { id: number; sender: string; subject: string; date: number; folder: string }[];
  /** 요청에 들었지만 지금은 없는 메일 수 */
  missing: number;
  letter: { to: string[]; cc: string[]; subject: string; body: string; replyTo: string | null } | null;
}

export interface Preset { name: string; imap: Endpoint; smtp: Endpoint; setupHint: string; needsLoginId: boolean }

export interface NewAccountInput {
  label: string;
  email: string;
  displayName: string;
  username: string;
  password: string;
  imap: Endpoint;
  smtp: Endpoint;
}

export interface Address { name: string | null; email: string }
export interface Flags { seen: boolean; flagged: boolean; answered: boolean; draft: boolean; deleted: boolean }

export type FolderRole = 'inbox' | 'sent' | 'drafts' | 'trash' | 'spam' | 'archive' | 'quarantine' | 'other';
export interface Folder {
  id: number;
  accountId: number;
  path: string;
  rawPath: string;
  role: FolderRole;
  /** 왼쪽 메뉴에 늘 보이는 폴더인가 (아니면 "폴더 더 보기" 안에 접힌다) */
  pinned: boolean;
}

/** 임시 저장한 메일의 목록 한 줄 */
export interface DraftInfo { id: number; accountId: number | null; subject: string; recipients: string; updated: number }

export type Category = 'important' | 'normal' | 'newsletter' | 'notice' | 'bill' | 'spam';

/** 메일의 분류 (규칙·AI·사용자가 정한다) */
export interface Classification {
  category: Category;
  importance: number;
  /** 스팸일 가능성 0~100 */
  spamScore: number;
  needsReply: boolean;
  /** 한 줄 요약 (AI가 분류했을 때만) */
  summary: string;
  reason: string;
  source: 'rule' | 'ai' | 'user';
}

export const CATEGORY_NAME: Record<Category, string> = { important: '중요', normal: '일반', newsletter: '뉴스레터', notice: '알림', bill: '청구', spam: '스팸' };
/** 분류 딱지의 색 (일반은 딱지를 붙이지 않는다) */
export const CATEGORY_TAG: Record<Category, string> = { important: 'tag-c-pink', normal: '', newsletter: 'tag-c-blue', notice: 'tag-c-teal', bill: 'tag-c-yellow', spam: '' };
export const SOURCE_NAME: Record<Classification['source'], string> = { rule: '규칙', ai: 'AI', user: '직접 고침' };

export type Provider = 'claude' | 'openai' | 'gemini' | 'grok' | 'kimi' | 'claudecode' | 'codex';

/** 연결할 수 있는 AI 서비스 하나의 설정과 이번 달 사용량 */
export interface ProviderInfo {
  id: Provider;
  name: string;
  /** 쓸 준비가 되었는가 (API 방식: 키가 있음 / 구독 방식: 프로그램이 설치됨) */
  hasKey: boolean;
  /** 구독 방식: API 키 대신 이 컴퓨터에 설치된 공식 프로그램(구독 로그인)으로 묻는다 */
  cli: boolean;
  model: string;
  defaultModel: string;
  baseUrl: string;
  defaultBaseUrl: string;
  /** 100만 토큰당 값(달러) */
  priceIn: number;
  priceOut: number;
  note: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  usedUsd: number;
}

export interface AiStatus {
  enabled: boolean;
  /** 지금 고른 서비스 */
  provider: Provider;
  providers: ProviderInfo[];
  /** 고른 서비스의 키가 있는가 */
  hasKey: boolean;
  capUsd: number;
  usedUsd: number;
  requests: number;
  /** "2026-12" */
  month: string;
  lastError: string | null;
  /** 격리함에 있는 메일 수 */
  quarantined: number;
}

export interface AgentRule { id: number; pattern: string; kind: 'allow' | 'block' | 'category'; category: Category | null }
export interface AgentAction {
  id: number;
  accountId: number;
  kind: 'quarantine' | 'restore' | 'relabel' | 'organize';
  actor: 'agent' | 'user';
  sender: string;
  subject: string;
  detail: string;
  created: number;
  undone: boolean;
}
export interface BackfillResult { classified: number; byAi: number; more: boolean }

/** 여러 통에 한꺼번에 하는 동작 */
export type BulkAction =
  | { kind: 'seen'; on: boolean }
  | { kind: 'flagged'; on: boolean }
  | { kind: 'move'; folderId: number }
  | { kind: 'trash' }
  | { kind: 'quarantine'; block: boolean }
  | { kind: 'restore'; allow: boolean }
  | { kind: 'deleteForever' };

export interface BulkOutcome {
  /** 서버에 바로 반영한 수 */
  done: number;
  /** 연결이 끊겨 적어 둔 수 */
  later: number;
  failed: number;
  error: string | null;
  failedIds: number[];
}

/** 폴더 정리 제안의 옮길 곳 */
export type OrganizeTarget = { kind: 'folder'; folderId: number } | { kind: 'new'; name: string };
export interface OrganizeRow {
  id: number;
  sender: string;
  subject: string;
  date: number;
  /** 지금 들어 있는 폴더 */
  folderId: number;
  /** 제안. 없으면 "그대로 둠" */
  target: OrganizeTarget | null;
  reason: string;
  source: 'local' | 'ai' | '';
}
export interface OrganizePlan {
  accountId: number;
  rows: OrganizeRow[];
  askedAi: number;
  aiNote: string | null;
  skipped: number;
}
export interface OrganizeMove { id: number; folderId: number | null; newName: string | null }

export interface MessageSummary {
  id: number;
  accountId: number;
  folderId: number;
  uid: number;
  from: Address | null;
  to: Address[];
  subject: string;
  snippet: string;
  /** 받은 시각 (unix 초) */
  date: number;
  flags: Flags;
  hasAttachments: boolean;
  classification: Classification | null;
  /** 이 메일이 든 폴더 */
  folderPath: string;
  folderRole: FolderRole;
  /** "나중에 다시 보기"로 정한 시각 (unix 초). 지났으면 다시 올라온 메일이다 */
  snoozeUntil: number | null;
}

/** 자주 쓰는 글 */
export interface Template { id: number; name: string; html: string }

/** 보낼 편지함의 한 줄 */
export interface OutboxItem {
  id: number;
  accountId: number;
  /** 보낼 시각 (unix 초) */
  sendAt: number;
  /** waiting 시각을 기다림 / sending 보내는 중 / failed 보내지 못함 / held 앱이 꺼져 있어 때를 놓침 */
  state: 'waiting' | 'sending' | 'failed' | 'held';
  error: string;
  subject: string;
  recipients: string;
}
export interface Queued { id: number; sendAt: number; scheduled: boolean; subject: string }
export interface OutboxEvent { sent: string | null; failed: string | null; queued: Queued | null }
export interface BackupFile { name: string; path: string; size: number; modified: number }
export interface Exported { path: string; count: number; missing: number }

/** 자연어 검색을 바꾼 검색 조건. 날짜는 YYYY-MM-DD */
export interface SearchFilters {
  words: string;
  sender: string | null;
  category: Category | null;
  hasAttachments: boolean;
  unreadOnly: boolean;
  dateFrom: string | null;
  dateTo: string | null;
}

export interface Attachment { name: string; mime: string; size: number }

export interface MessageView {
  summary: MessageSummary;
  to: Address[];
  cc: Address[];
  size: number;
  bodyFetched: boolean;
  bodyText: string | null;
  /** 정화한 HTML 문서. 글만 있는 메일이면 null */
  safeHtml: string | null;
  hasRemoteImages: boolean;
  attachments: Attachment[];
}

export interface SendFile { name: string; mime: string; size: number; /** base64 */ data: string }

/** 쓰는 중인 메일 */
export interface Draft {
  /** 임시 저장한 번호. 아직 저장한 적이 없으면 null */
  id: number | null;
  accountId: number | null;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  html: string;
  /** 답장하는 원래 메일 */
  replyTo: number | null;
  /** 전달하는 원래 메일 (그 메일의 첨부가 함께 간다) */
  forwardOf: number | null;
  /** 전달로 함께 가는 첨부 이름 (보여 주기용) */
  forwardFiles: string[];
  files: SendFile[];
}

export interface SendInput {
  accountId: number;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  subject: string;
  html: string;
  text: string;
  replyTo: number | null;
  forwardOf: number | null;
  attachments: { name: string; mime: string; data: string }[];
}

export interface Contact { id: number; name: string; email: string; company: string; title: string; phone: string; memo: string; auto: boolean }

/** 서명의 내용. DB에는 JSON 글로 들어간다. */
export interface SignatureData {
  company: string;
  title: string;
  person: string;
  phone: string;
  address: string;
  extra: string;
  /** 그림 서명(로고 등), data: 주소 */
  image: string;
  imageWidth: number;
  /** 이 서명을 기본으로 쓰는 계정 */
  defaultAccounts: number[];
}
export interface Signature { id: number; name: string; data: SignatureData }

export interface VaultKey { id: number; label: string; note: string }
export interface VaultView { keys: VaultKey[]; lastUsed: number | null }

export interface ListQuery {
  accountId?: number | null;
  unreadOnly?: boolean;
  before?: number | null;
  limit?: number;
  search?: string | null;
  folderId?: number | null;
  role?: FolderRole | null;
  category?: Category | null;
  /** 폴더를 가리지 않고 모든 폴더에서 */
  allFolders?: boolean;
  /** 이 주소가 보낸 메일만 */
  sender?: string | null;
  /** 이 주소와 주고받은 메일만 */
  party?: string | null;
  /** "나중에 다시 보기"로 미뤄 둔 메일만 */
  snoozed?: boolean;
  /** 이 시각(unix 초) 이후 / 전에 받은 메일만 */
  dateFrom?: number | null;
  dateTo?: number | null;
  hasAttachments?: boolean;
}

export const api = {
  listAccounts: () => invoke<Account[]>('list_accounts'),
  /** 왼쪽 메뉴의 계정 순서를 바꾼다 (위에서부터의 계정 번호) */
  setAccountOrder: (ids: number[]) => invoke<void>('set_account_order', { ids }),
  presetFor: (email: string) => invoke<Preset | null>('preset_for', { email }),
  addAccount: (input: NewAccountInput) => invoke<Account>('add_account', { input }),
  removeAccount: (accountId: number) => invoke<void>('remove_account', { accountId }),
  listMessages: (query: ListQuery) => invoke<MessageSummary[]>('list_messages', { query }),
  /** 바깥 그림을 항상 보여 주는 발신자 주소 */
  listImageSenders: () => invoke<string[]>('list_image_senders'),
  setImageSender: (email: string, on: boolean) => invoke<string[]>('set_image_sender', { email, on }),
  openMessage: (id: number, allowRemoteImages: boolean) =>
    invoke<MessageView | null>('open_message', { id, allowRemoteImages }),
  syncNow: (accountId: number | null = null) => invoke<void>('sync_now', { accountId }),
  // 아래 다섯은 서버에 닿지 못해 "나중에 반영"으로 적어 두었으면 true를 돌려준다.
  setSeen: (id: number, on: boolean) => invoke<boolean>('set_seen', { id, on }),
  setFlagged: (id: number, on: boolean) => invoke<boolean>('set_flagged', { id, on }),
  trashMessage: (id: number) => invoke<boolean>('trash_message', { id }),
  moveMessage: (id: number, folderId: number) => invoke<boolean>('move_message', { id, folderId }),
  deleteForever: (id: number) => invoke<boolean>('delete_forever', { id }),
  listFolders: (accountId: number) => invoke<Folder[]>('list_folders', { accountId }),
  pendingCount: () => invoke<number>('pending_count'),
  saveDraft: (draft: Draft) => invoke<number>('save_draft', { id: draft.id, json: JSON.stringify(draft) }),
  listDrafts: () => invoke<DraftInfo[]>('list_drafts'),
  getDraft: async (id: number): Promise<Draft | null> => {
    const json = await invoke<string | null>('get_draft', { id });
    return json ? { ...(JSON.parse(json) as Draft), id } : null;
  },
  deleteDraft: (id: number) => invoke<void>('delete_draft', { id }),
  autostartGet: () => invoke<boolean>('autostart_get'),
  autostartSet: (on: boolean) => invoke<boolean>('autostart_set', { on }),
  openLocked: (id: number, index: number) => invoke<string>('open_locked', { id, index }),
  printLocked: (label: string) => invoke<void>('print_locked', { label }),
  aiStatus: () => invoke<AiStatus>('ai_status'),
  aiSetEnabled: (on: boolean) => invoke<void>('ai_set_enabled', { on }),
  aiSetCap: (usd: number) => invoke<void>('ai_set_cap', { usd }),
  aiSetProvider: (provider: Provider) => invoke<void>('ai_set_provider', { provider }),
  aiSetKey: (provider: Provider, key: string) => invoke<void>('ai_set_key', { provider, key }),
  aiClearKey: (provider: Provider) => invoke<void>('ai_clear_key', { provider }),
  aiSaveProvider: (provider: Provider, model: string, baseUrl: string, priceIn: number | null, priceOut: number | null) =>
    invoke<void>('ai_save_provider', { provider, model, baseUrl, priceIn, priceOut }),
  aiTest: (provider: Provider) => invoke<string>('ai_test', { provider }),
  setFolderPinned: (folderId: number, pinned: boolean) => invoke<void>('set_folder_pinned', { folderId, pinned }),
  bulkAction: (ids: number[], action: BulkAction) => invoke<BulkOutcome>('bulk_action', { ids, action }),
  markFolderRead: (folderId: number) => invoke<BulkOutcome>('mark_folder_read', { folderId }),
  organizeSuggest: (ids: number[]) => invoke<OrganizePlan>('organize_suggest', { ids }),
  organizeApply: (moves: OrganizeMove[]) => invoke<BulkOutcome>('organize_apply', { moves }),
  aiSetAccount: (accountId: number, allowed: boolean) => invoke<void>('ai_set_account', { accountId, allowed }),
  aiRules: () => invoke<AgentRule[]>('ai_rules'),
  aiAddRule: (pattern: string, kind: 'allow' | 'block') => invoke<void>('ai_add_rule', { pattern, kind }),
  aiDeleteRule: (id: number) => invoke<void>('ai_delete_rule', { id }),
  aiModels: (provider: Provider) => invoke<string[]>('ai_models', { provider }),
  aiAddImportant: (pattern: string) => invoke<void>('ai_add_important', { pattern }),
  aiImportantWords: () => invoke<string[]>('ai_important_words'),
  aiSetImportantWords: (words: string[]) => invoke<string[]>('ai_set_important_words', { words }),
  aiApplyImportant: () => invoke<number>('ai_apply_important'),
  aiGuidance: () => invoke<string>('ai_guidance'),
  aiSetGuidance: (text: string) => invoke<string>('ai_set_guidance', { text }),
  aiActions: () => invoke<AgentAction[]>('ai_actions'),
  aiClassifyInbox: () => invoke<BackfillResult>('ai_classify_inbox'),
  aiUndo: (actionId: number) => invoke<boolean>('ai_undo', { actionId }),
  setCategory: (id: number, category: Category, remember: boolean) => invoke<void>('set_category', { id, category, remember }),
  quarantineMessage: (id: number, block: boolean) => invoke<boolean>('quarantine_message', { id, block }),
  restoreMessage: (id: number, allow: boolean) => invoke<boolean>('restore_message', { id, allow }),
  attachmentBytes: (id: number, index: number) => invoke<ArrayBuffer>('attachment_bytes', { id, index }),
  attachmentHtml: (id: number, index: number) => invoke<string>('attachment_html', { id, index }),
  saveAttachment: (id: number, index: number) => invoke<string>('save_attachment', { id, index }),
  openAttachment: (id: number, index: number) => invoke<void>('open_attachment', { id, index }),
  revealFile: (path: string) => invoke<void>('reveal_file', { path }),
  sendMail: (input: SendInput) => invoke<void>('send_mail', { input }),
  /** 보낼 편지함에 넣는다. sendAt이 없으면 10초 뒤(그 사이 취소할 수 있다), 있으면 그 시각에 나간다 */
  queueMail: (input: SendInput, draft: Draft, sendAt: number | null) =>
    invoke<Queued>('queue_mail', { input, draftJson: JSON.stringify({ ...draft, id: null }), sendAt }),
  listOutbox: () => invoke<OutboxItem[]>('list_outbox'),
  /** 보내기를 취소하고 쓰던 내용을 돌려받는다 */
  cancelOutbox: async (id: number): Promise<Draft | null> => {
    const json = await invoke<string>('cancel_outbox', { id });
    return json ? (JSON.parse(json) as Draft) : null;
  },
  sendOutboxNow: (id: number) => invoke<void>('send_outbox_now', { id }),
  snooze: (ids: number[], until: number) => invoke<number>('snooze', { ids, until }),
  unsnooze: (ids: number[]) => invoke<void>('unsnooze', { ids }),
  sideCounts: () => invoke<{ snoozed: number; outbox: number; approvals: number; mcpOn: boolean }>('side_counts'),
  mcpConnectStatus: () => invoke<McpConnect>('mcp_connect_status'),
  mcpConnectDesktop: (on: boolean) => invoke<string>('mcp_connect_desktop', { on }),
  mcpConnectCode: (on: boolean) => invoke<string>('mcp_connect_code', { on }),
  slackChatStatus: () => invoke<SlackChatStatus>('slack_chat_status'),
  slackChatSave: (settings: SlackChatSettings) => invoke<void>('slack_chat_save', { settings }),
  slackChatSetSecret: (which: 'bot' | 'app', value: string) => invoke<void>('slack_chat_set_secret', { which, value }),
  slackChatTest: () => invoke<string>('slack_chat_test'),
  remoteStatus: () => invoke<RemoteStatus>('remote_status'),
  remoteSave: (settings: RemoteSettings) => invoke<void>('remote_save', { settings }),
  /** 웹훅 주소·봇 토큰을 Keychain에 넣는다. 빈 값이면 지운다 */
  remoteSetSecret: (channelName: RemoteChannel, value: string) => invoke<void>('remote_set_secret', { channelName, value }),
  remoteTest: (channelName: RemoteChannel) => invoke<string>('remote_test', { channelName }),
  /** 이 컴퓨터의 시간대를 알려 준다 (UTC보다 몇 분 빠른가) */
  setZone: (minutes: number) => invoke<void>('set_zone', { minutes }),
  googleClient: () => invoke<GoogleClient>('google_client'),
  googleSaveClient: (clientId: string, secret: string) => invoke<void>('google_save_client', { clientId, secret }),
  /** 브라우저에서 Google 로그인을 마칠 때까지 기다린다 */
  addGmailAccount: (input: { label: string; email: string; displayName: string }) => invoke<Account>('add_gmail_account', { input }),
  gmailRelogin: (accountId: number) => invoke<void>('gmail_relogin', { accountId }),
  mcpStatus: () => invoke<McpStatus>('mcp_status'),
  mcpSetEnabled: (on: boolean) => invoke<void>('mcp_set_enabled', { on }),
  mcpRequests: () => invoke<McpRequest[]>('mcp_requests'),
  mcpApprove: (id: number) => invoke<string>('mcp_approve', { id }),
  mcpReject: (id: number) => invoke<void>('mcp_reject', { id }),
  listTemplates: () => invoke<Template[]>('list_templates'),
  saveTemplate: (template: Template) => invoke<Template>('save_template', { template }),
  deleteTemplate: (id: number) => invoke<void>('delete_template', { id }),
  backupNow: () => invoke<string>('backup_now'),
  listBackups: () => invoke<BackupFile[]>('list_backups'),
  restoreBackup: (name: string) => invoke<void>('restore_backup', { name }),
  restartApp: () => invoke<void>('restart_app'),
  exportFolder: (folderId: number, format: 'eml' | 'mbox') => invoke<Exported>('export_folder', { folderId, format }),
  nlSearch: (text: string, today: string) => invoke<SearchFilters>('nl_search', { text, today }),
  listContacts: () => invoke<Contact[]>('list_contacts'),
  saveContact: (contact: Contact) => invoke<Contact>('save_contact', { contact }),
  deleteContact: (id: number) => invoke<void>('delete_contact', { id }),
  suggestAddresses: (term: string) => invoke<Contact[]>('suggest_addresses', { term }),
  listSignatures: async (): Promise<Signature[]> => {
    const rows = await invoke<{ id: number; name: string; dataJson: string }[]>('list_signatures');
    return rows.map((r) => ({ id: r.id, name: r.name, data: { ...emptySignature(), ...JSON.parse(r.dataJson) } }));
  },
  saveSignature: (s: Signature) =>
    invoke<{ id: number }>('save_signature', { signature: { id: s.id, name: s.name, dataJson: JSON.stringify(s.data) } }),
  deleteSignature: (id: number) => invoke<void>('delete_signature', { id }),
  vaultList: (sender: string | null = null) => invoke<VaultView>('vault_list', { sender }),
  vaultAdd: (label: string, note: string, value: string) => invoke<VaultKey>('vault_add', { label, note, value }),
  vaultDelete: (id: number) => invoke<void>('vault_delete', { id }),
  vaultValue: (id: number, sender: string | null = null) => invoke<string>('vault_value', { id, sender }),
  stashDraft: (key: string, draft: Draft) => invoke<void>('stash_draft', { key, json: JSON.stringify(draft) }),
  takeDraft: async (key: string): Promise<Draft | null> => {
    const json = await invoke<string | null>('take_draft', { key });
    return json ? (JSON.parse(json) as Draft) : null;
  },
};

export function emptySignature(): SignatureData {
  return { company: '', title: '', person: '', phone: '', address: '', extra: '', image: '', imageWidth: 96, defaultAccounts: [] };
}

export function onMailChanged(fn: (e: { accountId: number; newCount: number }) => void): Promise<UnlistenFn> {
  return listen<{ accountId: number; newCount: number }>('mail-changed', (e) => fn(e.payload));
}

/** 승인을 기다리는 요청 수가 바뀌었다 */
export function onMcp(fn: (pending: number) => void): Promise<UnlistenFn> {
  return listen<number>('mcp-changed', (e) => fn(e.payload));
}

export function onOutbox(fn: (e: OutboxEvent) => void): Promise<UnlistenFn> {
  return listen<OutboxEvent>('outbox-changed', (e) => fn(e.payload));
}

export function onExportProgress(fn: (e: { done: number; total: number }) => void): Promise<UnlistenFn> {
  return listen<{ done: number; total: number }>('export-progress', (e) => fn(e.payload));
}

export function onSyncState(fn: (e: { accountId: number } & SyncState) => void): Promise<UnlistenFn> {
  return listen<{ accountId: number } & SyncState>('sync-state', (e) => fn(e.payload));
}

const ROLE_NAME: Partial<Record<FolderRole, string>> = { inbox: '받은편지함', sent: '보낸메일함', drafts: '임시보관함', trash: '휴지통', spam: '스팸메일함', archive: '보관함', quarantine: 'AI 격리함' };

/** 화면에 보이는 폴더 이름. 서버가 영어 기본 이름(Sent Messages, Junk…)을 주면 우리말로, 사용자가 지은 이름은 그대로. */
export function folderName(f: Folder): string {
  const standard = /^[\x20-\x7e]+$/.test(f.path) && !/[\\/]/.test(f.path);
  return (standard ? ROLE_NAME[f.role] : undefined) ?? f.path.replace(/^INBOX[./]/i, '');
}
