import { MAX_PERMISSION_SUMMARY_BYTES, permissionActions, type PermissionAction, type PermissionInspection, type PermissionLanguage, type PermissionProposal, type PermissionReceipt, type PermissionScope } from './protocol.js';

const actionCopy = {
  read: {
    id: 'Baca',
    en: 'Read',
  }, literal_write: {
    id: 'Edit nilai',
    en: 'Edit values',
  },
  formula_write: {
    id: 'Buat atau edit rumus',
    en: 'Create or edit formulas',
  }, append: {
    id: 'Tambah baris',
    en: 'Append rows',
  },
  format: {
    id: 'Format sel',
    en: 'Format cells',
  }, create_tab: {
    id: 'Buat tab',
    en: 'Create tabs',
  },
  rename_tab: {
    id: 'Ubah nama tab',
    en: 'Rename tabs',
  }, clear: {
    id: 'Kosongkan sel',
    en: 'Clear cells',
  },
  delete_rows: {
    id: 'Hapus baris',
    en: 'Delete rows',
  }, delete_columns: {
    id: 'Hapus kolom',
    en: 'Delete columns',
  },
  delete_tab: {
    id: 'Hapus tab',
    en: 'Delete tabs',
  },
} satisfies Record<PermissionAction, Record<PermissionLanguage, string>>;
const statusCopy = {
  active: {
    id: 'Izin aktif',
    en: 'Permission active',
  }, expired: {
    id: 'Izin kedaluwarsa',
    en: 'Permission expired',
  },
  revoked: {
    id: 'Izin dicabut',
    en: 'Permission revoked',
  }, not_granted: {
    id: 'Belum diberi izin',
    en: 'Permission not granted',
  },
  clock_invalid: {
    id: 'Waktu runtime perlu diperiksa',
    en: 'Runtime clock needs attention',
  },
} satisfies Record<PermissionInspection['status'], Record<PermissionLanguage, string>>;
export function safeLabel(value: string): string {
  return value.replace(/\p{Cf}/gu, character => `\\u{${character.codePointAt(0)?.toString(16)}}`)
    .replace(/[\\`*_{}\[\]<>()~|!]/gu, '\\$&');
}
function bounded(lines: string[]): string {
  const value = lines.join('\n');
  if (Buffer.byteLength(value) > MAX_PERMISSION_SUMMARY_BYTES) throw new Error('PERMISSION_SUMMARY_TOO_LARGE');
  return value;
}
function date(value: number): string { return new Date(value * 1000).toISOString().replace('.000Z', ' UTC'); }
function scopeLines(scope: PermissionScope, language: PermissionLanguage): string[] {
  const tabs = scope.tabs.kind === 'all'
    ? [language === 'id' ? 'Semua tab saat ini dan tab baru dalam file ini.' : 'All current and future tabs in this file.']
    : scope.tabs.tabs.map(tab => `Tab ${tab.sheet_id}: ${safeLabel(tab.range)}`);
  const actions = permissionActions.filter(action => scope.actions.includes(action)).map(action => actionCopy[action][language]);
  return [...tabs, `${language === 'id' ? 'Aksi' : 'Actions'}: ${actions.join(', ')}.`];
}
export function renderProposal(proposal: PermissionProposal, language: PermissionLanguage): string {
  const name = safeLabel(proposal.resource.definition.display_name);
  const alias = safeLabel(proposal.resource.definition.alias);
  const file = `https://docs.google.com/spreadsheets/d/${encodeURIComponent(proposal.resource.definition.physical_id)}`;
  return bounded([
    proposal.request.renew
      ? (language === 'id' ? 'Ciel — perpanjangan izin spreadsheet' : 'Ciel — spreadsheet permission renewal')
      : (language === 'id' ? 'Ciel — persetujuan pengelolaan spreadsheet' : 'Ciel — spreadsheet management permission'),
    `File: ${name} (${alias})`, file,
    `${language === 'id' ? 'Akun Google' : 'Google identity'}: ${safeLabel(proposal.resource.definition.principal)}`,
    ...scopeLines(proposal.request.scope, language),
    language === 'id' ? 'Berlaku 3 bulan kalender sejak keputusan dicatat Core. Dapat dicabut kapan saja.' : 'Valid for 3 calendar months from the Core decision. Revoke at any time.',
    `${language === 'id' ? 'Batas menjawab' : 'Reply deadline'}: ${date(proposal.expires_at)}`,
    language === 'id' ? 'Izin ini tidak membuktikan runtime atau semua aksi sudah siap dijalankan.' : 'This consent does not establish runtime readiness or support for every action.',
    language === 'id' ? 'Balas langsung pesan ini dengan setuju atau tidak. Bisa juga approve atau deny.' : 'Reply directly to this message with approve or deny.',
  ]);
}
export function renderInspection(value: PermissionInspection, language: PermissionLanguage): string {
  const lines = [
    `${safeLabel(value.resource.definition.display_name)} (${safeLabel(value.resource.definition.alias)})`,
    statusCopy[value.status][language],
  ];
  if (value.grant !== null) {
    lines.push(...scopeLines(value.grant.scope, language));
    lines.push(`${language === 'id' ? 'Berlaku sampai' : 'Expires'}: ${date(value.grant.expires_at)}`);
    lines.push(`${language === 'id' ? 'Zona kalender' : 'Calendar timezone'}: ${safeLabel(value.grant.timezone)}`);
  }
  lines.push(value.execution_ready
    ? (language === 'id' ? 'Runtime: siap.' : 'Runtime: ready.')
    : (language === 'id' ? 'Runtime: belum siap untuk eksekusi.' : 'Runtime: not ready for execution.'));
  return bounded(lines);
}
export function renderMenu(values: PermissionInspection[], language: PermissionLanguage): string {
  return bounded([
    language === 'id' ? 'Ciel — Resource & izin' : 'Ciel — Resources & permissions',
    ...(values.length === 0 ? [language === 'id' ? 'Belum ada resource pada pilihan ini.' : 'No resources in this selection.'] : values.map(value => renderInspection(value, language))),
    language === 'id' ? 'Menu ini menampilkan scope dan expiry. Izin tersimpan yang masih berlaku digunakan kembali untuk scope yang sama.' : 'This menu displays scope and expiry. Current saved permission is reused for the same scope.',
  ]);
}
export function notice(kind: 'checking' | 'unavailable' | 'busy' | 'retained' | 'unknown_delivery' | 'too_large', language: PermissionLanguage): string {
  const copy = {
    checking: {
      id: 'Ciel belum dapat memastikan hasil keputusan. Status perlu diperiksa; jangan membuat persetujuan baru.',
      en: 'Ciel cannot yet confirm the decision outcome. Check its status; do not create a replacement approval.',
    },
    unavailable: {
      id: 'Ciel tidak dapat memverifikasi balasan izin ini melalui jalur native saat ini.',
      en: 'Ciel cannot verify this permission reply through the current native path.',
    },
    busy: {
      id: 'Ciel sedang memproses balasan izin. Coba kembali setelah proses selesai.',
      en: 'Ciel is processing permission replies. Try again after completion.',
    },
    retained: {
      id: 'Proposal sudah tercatat. Pengiriman sebelumnya tidak diulang otomatis; periksa pesan dan status izin yang ada.',
      en: 'The proposal is already recorded. Previous delivery is not automatically repeated; inspect the existing message and permission status.',
    },
    too_large: {
      id: 'Ringkasan izin terlalu panjang untuk saluran ini. Ringkasan tidak dikirim pada percobaan ini; periksa status izin sebelum melanjutkan.',
      en: 'The complete permission summary exceeds this channel limit. No summary was sent by this attempt; inspect permission status before continuing.',
    },
    unknown_delivery: {
      id: 'Ciel belum dapat memastikan hasil permintaan atau pengiriman ringkasan. Periksa status yang tersimpan sebelum melanjutkan.',
      en: 'Ciel cannot confirm the request or summary delivery outcome. Inspect the retained status before continuing.',
    },
  } satisfies Record<string, Record<PermissionLanguage, string>>;
  return copy[kind][language];
}
export function renderReceipt(receipt: PermissionReceipt, current: PermissionInspection, language: PermissionLanguage): string {
  const outcomeCopy = {
    accepted: {
      id: 'Keputusan persetujuan tercatat.',
      en: 'Approval decision recorded.',
    },
    denied: {
      id: 'Permintaan izin ditolak.',
      en: 'Permission request denied.',
    },
    expired: {
      id: 'Proposal kedaluwarsa; belum diberi izin.',
      en: 'The proposal expired; permission was not granted.',
    },
    stale: {
      id: 'Balasan mengacu ke proposal lama; tidak memberi izin baru.',
      en: 'This reply refers to an old proposal; no new permission was granted.',
    },
    ambiguous: {
      id: 'Balasan belum dapat dikaitkan dengan ringkasan terkirim. Reply langsung ke ringkasan yang dimaksud.',
      en: 'This reply cannot be correlated to a delivered summary. Reply directly to the intended summary.',
    },
  } satisfies Record<PermissionReceipt['outcome'], Record<PermissionLanguage, string>>;
  return bounded([outcomeCopy[receipt.outcome][language], renderInspection(current, language)]);
}
