translatePage();
const apiBase = '/api/admin';
const $ = (selector) => document.querySelector(selector);
const bankModal = $('#bank-modal');
const bankForm = $('#bank-form');
const loginModal = $('#login-modal');
const loginForm = $('#login-form');
const webhookModal = $('#webhook-modal');
const webhookForm = $('#webhook-form');
const botModal = $('#bot-modal');
const botForm = $('#bot-form');
const defaultVcbUserAgent =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.7727.56 Safari/537.36';
const bankNames = {
  VCBBANK: ['Vietcombank', 'VCB'],
  MBBANK: ['MB Bank', 'MB'],
  ACBBANK: ['ACB', 'ACB'],
  TPBANK: ['TPBank', 'TP'],
  TECHCOMBANK: ['Techcombank', 'TCB'],
  VPBANK: ['VPBank', 'VPB'],
  VIETINBANK: ['VietinBank', 'CTG'],
  BIDV: ['BIDV', 'BIDV'],
  OCB: ['OCB', 'OCB'],
  TIMO: ['Timo', 'Timo'],
  TEST: [t('Simulated'), 'TEST'],
};
const bankHints = {
  VCBBANK: t('The username is the phone number you registered with VCB Digibank. Mypay also needs the Device ID of a browser you have saved at Vietcombank.'),
  TECHCOMBANK: t('The username is not your phone number. Techcombank asks for a new approval every 30 minutes, or after 5 minutes when “Scan all the time” is off in Settings.'),
  VPBANK:
    t('In the VPBank NEO app, turn on balance-change sharing and get the share code and PIN. No bank password needed.'),
  BIDV: t('The username is your phone number. After saving, press “Connect”. Opening the BIDV app on your phone ends this session.'),
  VIETINBANK: t('After saving, press “Connect” to enter the captcha.'),
  OCB: t('After saving, press “Connect” to enter the OTP or approve in the OCB OMNI app.'),
  TIMO: t('The username is your phone number. After saving, press “Connect” to enter the OTP.'),
};
// Only without a captcha service, see loadIdentity().
const captchaHints = {
  MBBANK: t('After saving, you type the captcha yourself. Do it again when MB Bank ends the session or Mypay restarts.'),
  ACBBANK: t('After saving, you type the captcha yourself, and a SafeKey the first time. Do it again when ACB ends the session or Mypay restarts.'),
};
// Each sheet in public/guide/ holds the pictures of its steps, 3 in a row and 2 rows.
const bankGuides = {
  VCBBANK: {
    pictures: 'vietcombank',
    steps: [
      t('Press “Get the Device ID for me” below. A Vietcombank window opens on the computer that runs Mypay. With Docker or on a server, open vcbdigibank.vietcombank.com.vn in your own browser instead.'),
      t('Log in there. The username is your registered phone number.'),
      t('Enter the OTP if Vietcombank asks for it. If it comes from the VCB Digibank app, update that app to its newest version first.'),
      t('When asked to save the browser, press “Lưu” (Save).'),
      t('Come back here. Mypay has taken the Device ID and User-Agent from that window. Fill in the other fields and save.'),
      t('Only with Docker or on a server: on the Vietcombank page, press F12, open Console and paste the command from “Or get the Device ID by hand” below. Copy the code it shows into the Device ID field.'),
    ],
  },
  TECHCOMBANK: {
    pictures: 'techcombank',
    steps: [
      t('Update the Techcombank Mobile app to its newest version, open it and tap the circle with your initials.'),
      t('Choose “Cài đặt” (Settings).'),
      t('Choose “Thông tin cá nhân” (Personal information).'),
      t('Enter the “Tên tài khoản” (account name) shown there as the username here. The password is the one of the app.'),
      t('Keep the app open and save the bank here. Then tap the message that appears in the app.'),
      t('Press “Cho phép đăng nhập” (Allow the login) within 2 minutes. You do this again each time Mypay restarts or you save this bank.'),
    ],
  },
};
// How to read the id of a browser the bank already trusts.
const deviceHelp = {
  TPBANK: {
    steps: [
      t('Log in to https://ebank.tpb.vn/retail/vX/ in your browser.'),
      t('Press F12 and open the Console tab.'),
      t('Paste the command below, press Enter and copy the result (without the quotes).'),
    ],
    script: 'localStorage.deviceId',
  },
  VCBBANK: {
    steps: [
      t('Log in to https://vcbdigibank.vietcombank.com.vn/auth and choose to save the browser when asked.'),
      t('On that same page, press F12 and open the Console tab.'),
      t('Paste the command below, press Enter and copy the code it shows.'),
      t('The User-Agent must come from that same browser: run navigator.userAgent to get it.'),
    ],
    script: `(async () => {
  let vcbRequire;
  window.webpackChunkremotes_authentication.push([
    [Date.now()],
    {},
    (require) => {
      vcbRequire = require;
    },
  ]);
  await Promise.all([vcbRequire.e(4742), vcbRequire.e(5540)]);
  const fingerprint = await vcbRequire(65540).load({ monitoring: false });
  const { visitorId } = await fingerprint.get({});
  prompt('VCB device_id - copy this text', visitorId);
})().catch(console.error);`,
  },
};
let role = 'admin';
const isDemo = /\/demo\/?$/i.test(location.pathname);
const subtitles = {
  orders: t('Search payment requests and check their status'),
  overview: t('Follow your cash flow and the activity of your accounts'),
  banks: t('Manage the bank accounts that receive money'),
  transactions: t('History of recorded incoming transactions'),
  bots: t('Get payments and bank errors on Telegram, Discord or by email'),
  customers: t('Manage stores, plans and account access'),
  webhooks: t('Connect your website to Mypay'),
  connect: t('Connect Claude and other AI tools to Mypay'),
  settings: t('Language, appearance and how often banks are scanned'),
};

let banks = [];
let webhooks = [];
let bots = [];
let editingBot = null;
let editingBankName = null;
let editingWebhookName = null;
let searchTimer;
// Only the newest refresh and the newest search may draw: an older answer can arrive later.
let lastRefresh = 0;
let lastSearch = 0;
let lastSettings = 0;
/** Whether the open form has input that closing it would lose. */
let typed = false;

async function api(path, options = {}) {
  const response = await request(`${apiBase}${path}`, {
    headers: { 'Content-Type': 'application/json' },
    credentials: 'same-origin',
    ...options,
  });
  const data = await response.json().catch(() => ({}));
  if (response.status === 401) {
    throw new Error(t('Your session has expired. Reload the page to log in.'));
  }
  if (!response.ok) {
    const message = Array.isArray(data.message)
      ? data.message.join(', ')
      : translateMessage(data.message) || t('Request failed');
    throw new Error(message);
  }
  return data;
}

async function refreshAll() {
  const refresh = ++lastRefresh;
  const button = $('#refresh-button');
  button.classList.add('spinning');
  const answers = await Promise.allSettled([
    api('/overview'),
    role === 'admin' ? api('/banks') : null,
    role === 'admin' ? api('/webhooks') : null,
    role === 'admin' ? api('/bots') : null,
    api(`/stats?${new URLSearchParams(overviewPeriod.range())}`),
    api(`/stats?${new URLSearchParams(lastDays(14))}`),
    role === 'admin' && !isDemo ? api('/health') : null,
  ]);
  if (refresh !== lastRefresh) return;
  try {
    // One failed answer must not keep the others from being shown.
    const [overview, newBanks, newWebhooks, newBots, flow, recentDays, health] =
      answers.map((answer) => answer.value);
    banks = newBanks ?? banks;
    webhooks = newWebhooks ?? webhooks;
    bots = newBots ?? bots;
    if (overview) renderOverview(overview);
    const operational = role === 'admin' && !isDemo;
    $('#health-panel').classList.toggle('hidden', !operational);
    if (operational) renderHealth(health, overview?.banks);
    if (flow) renderFlow(flow);
    if (recentDays) renderRecentDays(recentDays);
    if (overview && newBanks && newWebhooks) {
      renderStart(overview.transactions.total);
    }
    if (newBanks) renderBanks();
    if (newWebhooks) renderWebhooks();
    renderPrompt();
    if (newBots) renderBots();
    const failed = answers.find((answer) => answer.status === 'rejected');
    if (failed) showToast(failed.reason.message);
    if (currentPage() === 'orders') await loadOrders();
    if (currentPage() === 'transactions') await loadTransactions();
  } catch (error) {
    showToast(error.message);
  } finally {
    if (refresh === lastRefresh) button.classList.remove('spinning');
  }
}

// ---------- Period ----------
// Days are those of Vietnam, as on the server, wherever this browser is.
const isoDay = (time) => new Date(time).toISOString().slice(0, 10);
const daysAgo = (days) => isoDay(Date.now() + 7 * 36e5 - days * 864e5);

const lastDays = (days) => ({ from: daysAgo(days - 1), to: daysAgo(0) });

function monthRange(monthsAgo) {
  const today = daysAgo(0);
  const [year, month] = today.split('-').map(Number);
  const first = isoDay(Date.UTC(year, month - 1 - monthsAgo, 1));
  const last = isoDay(Date.UTC(year, month - monthsAgo, 0));
  return { from: first, to: last > today ? today : last };
}

const periods = {
  today: [t('Today'), () => lastDays(1)],
  yesterday: [t('Yesterday'), () => ({ from: daysAgo(1), to: daysAgo(1) })],
  week: [t('Last {} days', 7), () => lastDays(7)],
  days30: [t('Last {} days', 30), () => lastDays(30)],
  days90: [t('Last {} days', 90), () => lastDays(90)],
  thisMonth: [t('This month'), () => monthRange(0)],
  lastMonth: [t('Last month'), () => monthRange(1)],
};

/** A list of periods, with two dates for any other one. */
function periodPicker(root, value, onChange) {
  const select = root.querySelector('select');
  const [from, to] = root.querySelectorAll('input');
  select.append(
    ...Object.entries(periods).map(([key, [label]]) => new Option(label, key)),
    new Option(t('Choose dates…'), 'custom'),
  );
  select.value = value;
  // What was shown last: the dates while they are being changed may not be valid.
  let range = periods[value]?.[1]() ?? {};
  const update = () => {
    const custom = select.value === 'custom';
    root.querySelector('.period-dates').classList.toggle('hidden', !custom);
    if (custom) {
      const today = daysAgo(0);
      from.max = today;
      to.max = today;
      from.value ||= range.from || daysAgo(29);
      to.value ||= range.to || today;
      if (from.value > to.value) {
        showToast(t('The start date must not be after the end date'));
        return;
      }
      if (Date.parse(to.value) - Date.parse(from.value) > 366 * 864e5) {
        showToast(t('Choose a start date and an end date, at most a year apart'));
        return;
      }
      range = { from: from.value, to: to.value };
    }
    onChange();
  };
  root.addEventListener('change', update);
  return {
    range: () =>
      select.value === 'custom' ? range : periods[select.value]?.[1]() ?? {},
    label: () =>
      select.value === 'custom'
        ? [range.from, range.to]
            .map((day) => day.split('-').reverse().join('/'))
            .join(' – ')
        : select.selectedOptions[0].text,
  };
}

const overviewPeriod = periodPicker($('#overview-period'), 'days30', () => refreshAll());
const transactionPeriod = periodPicker($('#transaction-period'), '', () =>
  loadTransactions(),
);

// ---------- Overview ----------
/** Draws only what changed, so that the keyboard focus and selected text stay. */
function setHtml(element, html) {
  if (element.drawn === html) return;
  element.drawn = html;
  const focused = element.contains(document.activeElement)
    ? [...document.activeElement.attributes].find(({ name }) => name.startsWith('data-'))
    : null;
  element.innerHTML = html;
  if (!focused) return;
  element
    .querySelector(`[${focused.name}="${CSS.escape(focused.value)}"]`)
    ?.focus({ preventScroll: true });
}

/** Turns a control off while `work` runs. The browser then takes the focus from it, so it, or
    the one that is drawn in its place meanwhile, gets it back. */
async function whileBusy(control, work) {
  const { name, value } = [...control.attributes].find(({ name }) => name.startsWith('data-'));
  const focused = control === document.activeElement;
  control.disabled = true;
  try {
    await work();
  } finally {
    control.disabled = false;
    if (focused && document.activeElement === document.body) {
      document.querySelector(`[${name}="${CSS.escape(value)}"]`)?.focus({ preventScroll: true });
    }
  }
}

function renderRecentDays(days) {
  const today = days.at(-1);
  $('#stat-today-amount').textContent = formatMoney(today.amount);
  $('#stat-today-count').textContent = today.count;
  renderMiniBars(days.slice(-7).map((day) => day.amount));
  renderSpark(days.map((day) => day.count));
}

function renderFlow(flow) {
  const amount = flow.reduce((sum, point) => sum + point.amount, 0);
  const count = flow.reduce((sum, point) => sum + point.count, 0);
  const { from, to } = overviewPeriod.range();
  // A single day comes hour by hour.
  const days = from === to ? 1 : flow.length;
  $('#stat-period').textContent = formatMoney(amount);
  $('#stat-period-label').textContent = overviewPeriod.label();
  $('#flow-count').textContent = count;
  $('#flow-avg').textContent = formatMoney(Math.round(amount / days));
  const unit = $('#flow-unit');
  unit.disabled = from === to;
  const groups = new Map();
  for (const point of flow) {
    const day = new Date(Date.parse(point.at) + 7 * 36e5);
    if (unit.value === 'week') day.setUTCDate(day.getUTCDate() - (day.getUTCDay() + 6) % 7);
    const key = from === to ? point.at : isoDay(day).slice(0, unit.value === 'month' ? 7 : 10);
    groups.set(key, (groups.get(key) || 0) + point.amount);
  }
  const values = [...groups.values()];
  renderFlowChart(values.length === 1 ? [values[0], values[0]] : values);
  const at = new Intl.DateTimeFormat(dateLocale, {
    ...(from === to
      ? { hour: '2-digit', minute: '2-digit' }
      : { day: '2-digit', month: '2-digit', year: 'numeric' }),
    timeZone: 'Asia/Ho_Chi_Minh',
  });
  $('#flow-from').textContent = at.format(new Date(flow[0].at));
  $('#flow-to').textContent = at.format(new Date(flow.at(-1).at));
}

function renderHealth(data, gateways) {
  const state = $('#health-state');
  const target = $('#health-data');
  if (!data) {
    state.classList.add('is-error');
    state.textContent = t('Health check unavailable');
    target.replaceChildren();
    return;
  }
  const {backup, uptimeSeconds: seconds} = data;
  const backupLabel = !backup ? t('Not configured') :
    backup.failed ? t('Backup verification failed') :
    backup.verifiedAt ? formatDate(backup.verifiedAt) : t('Checking');
  const warning = data.failed || data.delayed || data.reviews || backup?.failed || !gateways || gateways.errors;
  state.classList.toggle('is-error', Boolean(warning));
  state.textContent = (warning ? t('Needs attention') : t('Server responding')) +
    (data.simulator ? ' · TEST' : '');
  const elapsed = Math.floor(seconds/3600)+'h '+Math.floor(seconds%3600/60)+'m';
  const entries = [
    [t('Version'), data.version],
    [t('Server uptime'), elapsed],
    [t('Database size'), (data.databaseBytes/1048576).toLocaleString(numberLocale,{maximumFractionDigits:2})+' MiB'],
    [t('Daily snapshot'), backupLabel],
    [t('Banks ready'), gateways ? gateways.ready+'/'+gateways.enabled : '—'],
    [t('Open orders'), data.open],
    [t('Payments awaiting review'), data.reviews],
    [t('Waiting deliveries'), data.waiting],
    [t('Overdue by 5 minutes'), data.delayed],
    [t('Failed deliveries'), data.failed],
  ];
  setHtml(target, entries.map(([label,value]) =>
    `<div><small class="muted">${escapeHtml(label)}</small><strong>${escapeHtml(value)}</strong></div>`
  ).join(''));
}

function renderOverview(overview) {
  const { ready, enabled, errors } = overview.banks;
  $('#stat-ready').textContent = `${ready}/${enabled}`;
  $('#flow-status').textContent = errors ? t('{} failed', errors) : t('Watching');
  $('#flow-status').classList.toggle('is-error', errors > 0);
  renderGauge(overview.banks);
  $('#count-banks').textContent = overview.banks.total;
  $('#count-webhooks').textContent = webhooks.length;
  $('#count-tx').textContent = overview.transactions.total;
  renderCardStack();
  renderRecent(overview.recentTransactions);
}

/** What is left to do on a new installation. */
function renderStart(transactions) {
  const steps = [
    [
      transactions > 0,
      t('Try it with fake money'),
      t('Create a fake transfer and see how Mypay reports it. No bank needed.'),
      t('Try it'),
      'data-simulator="try"',
    ],
    [
      banks.length > 0,
      t('Add your bank'),
      t('The account that receives money from your customers.'),
      t('Add bank'),
      'data-action="add-bank"',
    ],
    [
      webhooks.length > 0,
      t('Connect your website'),
      t('Copy a prompt for your AI tool, then add the address of your website.'),
      t('Open'),
      'data-open-page="webhooks"',
    ],
    [
      bots.length > 0,
      t('Get notified'),
      t('Payments and bank errors on Telegram, Discord or by email.'),
      t('Open'),
      'data-open-page="bots"',
    ],
  ];
  const finished = steps.every(([done]) => done);
  $('#start-card').classList.toggle(
    'hidden',
    finished || prefs.get('start') === 'hidden',
  );
  const html = steps
    .map(
      ([done, title, text, button, action]) => `
      <li class="${done ? 'done' : ''}">
        <div>
          <strong>${title}</strong>
          <p class="muted small">${text}</p>
        </div>
        ${
          done
            ? `<span class="chip-ok">${t('Done')}</span>`
            : `<button class="btn ghost small" ${action} type="button">${button}</button>`
        }
      </li>`,
    )
    .join('');
  setHtml($('#start-steps'), html);
}

async function setSimulator(on) {
  try {
    await api('/settings/simulator', {
      method: 'PUT',
      body: JSON.stringify({ enabled: on }),
    });
    showToast(on ? t('Simulator turned on') : t('Simulator turned off'));
  } catch (error) {
    $('#setting-simulator').checked = !on;
    showToast(error.message);
  }
  await loadIdentity();
}

function renderMiniBars(values) {
  const max = Math.max(...values, 1);
  $('#mini-bars').innerHTML = values
    .map((value) => {
      const height = Math.max(10, Math.round((value / max) * 100));
      return `<span class="${
        value ? '' : 'dim'
      }" style="height:${height}%"></span>`;
    })
    .join('');
}

function renderSpark(values) {
  const points = scalePoints(values, 80, 32, 4);
  $('#spark').innerHTML = `<path d="${smoothPath(points)}" />`;
}

function renderFlowChart(values) {
  const points = scalePoints(values, 600, 150, 14);
  const line = smoothPath(points);
  $('#flow-chart').innerHTML = `
    <defs>
      <linearGradient id="flow-gradient" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-opacity="0.25" />
        <stop offset="1" stop-opacity="0" />
      </linearGradient>
    </defs>
    <path d="M0 14H600 M0 44H600 M0 74H600 M0 104H600 M0 136H600" stroke="var(--line)" stroke-dasharray="5 4" />
    <path class="area" d="${line} L600 150 L0 150 Z" />
    <path class="line" d="${line}" />`;
}

function renderGauge({ enabled, ready, total }) {
  const percent = enabled ? Math.round((ready / enabled) * 100) : 0;
  $('#gauge-enabled').textContent = `${enabled}/${total}`;
  $('#gauge-caption').textContent = enabled
    ? t('{} banks logged in', ready)
    : t('No bank is turned on');
  $('#gauge-value').textContent = `${percent}%`;
  $('#gauge-fill').style.strokeDasharray = `${percent} 100`;
}

function renderCardStack() {
  const cards = banks.slice(0, 3);
  $('#card-stack').innerHTML = cards.length
    ? cards
        .map(
          (bank) => `
          <div class="bank-card">
            <span>${escapeHtml(bankName(bank.type))}</span>
            <b>${escapeHtml(groupDigits(bank.account))}</b>
            <span>${escapeHtml(bank.accountName || bank.name)}</span>
          </div>`,
        )
        .join('')
    : `<div class="bank-card"><span>Mypay</span><b>•••• •••• ••••</b><span>${t('No account yet')}</span></div>`;
}

function renderRecent(payments) {
  const rows = payments.slice(0, 5).map((p) => `
    <tr>
      <td>${formatDate(p.date)}</td>
      <td><b>${escapeHtml(bankName(p.gate))}</b><br>${escapeHtml(p.account_receiver || '')}</td>
      <td class="content">${escapeHtml(p.content || p.transaction_id)}</td>
      <td class="right">+${formatMoney(p.amount)}</td>
    </tr>`).join('');
  setHtml($('#recent-list'), rows
    ? `<table><thead><tr><th>${t('Time')}</th><th>${t('Receiving account')}</th>
       <th>${t('Description')}</th><th class="right">${t('Amount')}</th></tr></thead>
       <tbody>${rows}</tbody></table>`
    : `<p class="empty">${t('No transactions yet.')}</p>`);
}

// ---------- Banks ----------
function renderBanks() {
  const html = banks.length
    ? banks
        .map(
          (bank) => `
          <article class="card">
            <div class="item-head">
              <div class="item-title">
                <span class="bank-badge">${bankShortName(bank.type)}</span>
                <div>
                  <h3>${escapeHtml(bankName(bank.type))}</h3>
                  <p>${escapeHtml(bank.name)}</p>
                </div>
              </div>
              <label class="switch" title="${t('Turn the gateway on or off')}">
                <input type="checkbox" data-bank-toggle="${escapeHtml(
                  bank.name,
                )}" ${bank.enabled ? 'checked' : ''}
                  aria-label="${t('Turn on gateway {}', escapeHtml(bank.name))}" />
                <span></span>
              </label>
            </div>
            <div class="meta">
              <div><span>${t('Account number')}</span><strong>${escapeHtml(
                bank.account,
              )}</strong></div>
              <div><span>${t('Account holder')}</span><strong>${escapeHtml(
                bank.accountName || '—',
              )}</strong></div>
              <div><span>${t('Username')}</span><strong>${escapeHtml(
                bank.maskedLoginId || '—',
              )}</strong></div>
              <div><span>${t('Bank BIN')}</span><strong>${escapeHtml(
                bank.bankId || '—',
              )}</strong></div>
            </div>
            <div class="item-foot">
              ${statusBadge(bank.status)}
              <div class="actions">
                ${
                  bank.enabled && (bank.needsOwner || bank.type === 'ACBBANK')
                    ? `<button class="btn primary small" data-bank-login="${escapeHtml(
                        bank.name,
                      )}" type="button">${t('Connect')}</button>`
                    : ''
                }
                <button class="btn ghost small" data-bank-edit="${escapeHtml(
                  bank.name,
                )}" type="button">${t('Edit')}</button>
              </div>
              ${
                bank.status.message
                  ? `<p class="item-error">${escapeHtml(
                      translateMessage(bank.status.message),
                    )}</p>`
                  : ''
              }
            </div>
          </article>`,
        )
        .join('')
    : `<article class="card empty-card"><p class="empty">${t('No banks yet. Press “Add bank” to start.')}</p></article>`;
  setHtml($('#banks-grid'), html);
}

async function toggleBank(input) {
  try {
    await api(`/banks/${encodeURIComponent(input.dataset.bankToggle)}/toggle`, {
      method: 'PATCH',
      body: JSON.stringify({ enabled: input.checked }),
    });
    showToast(input.checked ? t('Bank turned on') : t('Bank turned off'));
    await refreshAll();
  } catch (error) {
    input.checked = !input.checked;
    showToast(error.message);
  }
}

function openBankModal(name) {
  const bank = name ? banks.find((item) => item.name === name) : null;
  editingBankName = bank?.name || null;
  bankForm.reset();
  $('#bank-form-error').classList.add('hidden');
  $('#bank-name').readOnly = Boolean(bank);
  $('#bank-modal-title').textContent = bank
    ? t('Edit {}', bankName(bank.type))
    : t('Add bank');
  $('#bank-submit-button').textContent = bank
    ? t('Save changes')
    : t('Save bank');
  $('#bank-enabled-label').textContent = bank
    ? t('Turn the gateway on after saving')
    : t('Turn on and log in right after adding');

  if (bank) {
    bankForm.elements.name.value = bank.name;
    bankForm.elements.type.value = bank.type;
    bankForm.elements.account.value = bank.account;
    bankForm.elements.accountName.value = bank.accountName || '';
    bankForm.elements.bankId.value = bank.bankId || '';
    bankForm.elements.userAgent.value = bank.userAgent || '';
    bankForm.elements.enabled.checked = bank.enabled;
  }
  updateBankFields(!bank);
  openModal(bankModal);
  (bank ? bankForm.elements.account : bankForm.elements.name).focus();
}

/** The saved bank, while the form still describes the same one: only then empty fields keep their value. */
const savedBank = () =>
  banks.find(
    (bank) =>
      bank.name === editingBankName && bank.type === $('#bank-type').value,
  );

function updateBankFields(setDefaultBankId = true) {
  const type = $('#bank-type').value;
  const saved = savedBank();
  const defaults = {
    MBBANK: '970422',
    ACBBANK: '970416',
    TPBANK: '970423',
    VCBBANK: '970436',
    TECHCOMBANK: '970407',
    VPBANK: '970432',
    VIETINBANK: '970415',
    BIDV: '970418',
    OCB: '970448',
    TIMO: '963388',
  };
  if (setDefaultBankId) $('#bank-id').value = saved?.bankId || defaults[type];
  const requiresDevice = type === 'TPBANK' || type === 'VCBBANK';
  const isShare = type === 'VPBANK';
  $('#bank-login-id-label').textContent = isShare
    ? t('Share code (KeyShare)')
    : t('Username');
  $('#bank-password-label').textContent = isShare
    ? t('Sharing PIN')
    : t('Bank password');
  const hint = bankHints[type] || (ownerTypesCaptcha && captchaHints[type]);
  $('#bank-hint').textContent = hint || '';
  $('#bank-hint').classList.toggle('hidden', !hint);
  const guide = bankGuides[type];
  $('#bank-guide').open = false;
  $('#bank-guide').classList.toggle('hidden', !guide);
  if (guide)
    $('#guide-steps').innerHTML = guide.steps
      .map(
        (step, index) =>
          `<li><div class="guide-picture" style="background-image: url(guide/${guide.pictures}.svg); background-position: ${(index % 3) * 50}% ${Math.floor(index / 3) * 100}%"></div>${escapeHtml(step)}</li>`,
      )
      .join('');
  const help = deviceHelp[type];
  $('#device-help').classList.toggle('hidden', !help);
  if (help) {
    $('#device-steps').innerHTML = help.steps
      .map((step) => `<li>${escapeHtml(step)}</li>`)
      .join('');
    $('#device-script').textContent = help.script;
  }
  const requiresUserAgent = type === 'VCBBANK';
  const requiresCredentials = type !== 'TECHCOMBANK';
  $('#bank-login-id').required = requiresCredentials && !saved;
  $('#bank-login-id').placeholder = saved
    ? t('Leave empty to keep the current username')
    : '';
  $('#bank-password').required = requiresCredentials && !saved;
  $('#bank-password').placeholder = saved
    ? t('Leave empty to keep the current password')
    : '';
  $('#device-id-field').classList.toggle('hidden', !requiresDevice);
  $('#device-id').required = requiresDevice && !saved;
  $('#user-agent-field').classList.toggle('hidden', !requiresUserAgent);
  const userAgent = $('#bank-user-agent');
  userAgent.required = requiresUserAgent;
  if (!requiresUserAgent) userAgent.value = '';
  else if (!userAgent.value.trim())
    userAgent.value = saved?.userAgent || defaultVcbUserAgent;
  $('#device-window').classList.toggle('hidden', !requiresDevice);
  stopDeviceSearch();
}

// ---------- Device ID ----------
// The bank opens in a window of the computer that runs Mypay; the server keeps the id.
let deviceSearch = null;

function stopDeviceSearch() {
  // The answer that opens the window names it, so that no other window gets closed.
  deviceSearch?.opened
    .then(({ id }) => api(`/device-id?id=${id}`, { method: 'DELETE' }))
    .catch(() => {});
  deviceSearch = null;
  showDeviceState({});
}

function showDeviceState({ open, found, error }) {
  const type = $('#bank-type').value;
  $('#device-find').disabled = Boolean(open && !found);
  $('#device-status').textContent = error
    ? translateMessage(error)
    : found && type === 'VCBBANK'
    ? t('Device ID found. Finish logging in in that window and choose to save the browser, then save the bank here.')
    : found
    ? t('Device ID found, you can save the bank now.')
    : open
    ? t('Log in to your bank in the window that opens. Nothing you type there is stored.')
    : t('Opens the login page of your bank on the computer that runs Mypay.');
  const input = $('#device-id');
  input.disabled = Boolean(found);
  if (found) input.value = '';
  input.placeholder = found
    ? t('Taken from the window')
    : savedBank()?.deviceIdConfigured
    ? t('Leave empty to keep the current Device ID')
    : '';
}

async function pollDevice(search, request) {
  let state;
  try {
    state = await request;
    search.failures = 0;
  } catch (error) {
    search.failures += 1;
    // Without a first answer no window was opened; later the connection may only be cut briefly.
    state = { open: search.id && search.failures < 5, found: search.found };
    if (!state.open) state.error = error.message;
  }
  if (deviceSearch !== search) return;
  search.id ??= state.id;
  if (state.id && state.id !== search.id) {
    deviceSearch = null;
    showDeviceState({
      error: 'Another page of Mypay opened its own window. Open the window again here',
    });
    return;
  }
  search.found = Boolean(state.found && !state.error);
  showDeviceState(state);
  if (state.open)
    setTimeout(() => {
      if (deviceSearch === search) pollDevice(search, api('/device-id'));
    }, 1500);
}

$('#device-find').addEventListener('click', () => {
  const opened = api('/device-id', {
    method: 'POST',
    body: JSON.stringify({ type: $('#bank-type').value }),
  });
  deviceSearch = { opened, id: null, found: false, failures: 0 };
  showDeviceState({ open: true });
  pollDevice(deviceSearch, opened);
});

bankForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const formData = new FormData(bankForm);
  const payload = Object.fromEntries(
    [
      'name',
      'type',
      'loginId',
      'password',
      'account',
      'accountName',
      'bankId',
      'deviceId',
      'userAgent',
    ].map((key) => [key, formData.get(key)]),
  );
  payload.enabled = formData.get('enabled') === 'on';
  if (deviceSearch?.found) payload.deviceFromWindow = deviceSearch.id;
  const wasEditing = Boolean(editingBankName);
  let saved;
  await submitForm(bankForm, '#bank-form-error', async () => {
    saved = await api(
      wasEditing ? `/banks/${encodeURIComponent(editingBankName)}` : '/banks',
      {
        method: wasEditing ? 'PATCH' : 'POST',
        body: JSON.stringify(payload),
      },
    );
  });
  if (!saved) return;
  if (!saved.enabled) showToast(t('Changes saved'));
  else if (saved.needsOwner && !modalIsOpen()) openLoginModal(saved.name);
  else
    showToast(
      wasEditing
        ? t('Updated, logging in again.')
        : t('Bank added, logging in in the background.'),
    );
});

// ---------- Bank login ----------
let loginBankName = null;
let loginChallengeId = null;
/** Counts the openings of the window, so that only the newest one asks for news. */
let loginRun = 0;

async function openLoginModal(name) {
  loginBankName = name;
  $('#login-modal-title').textContent = t('Connect {}', name);
  showLoginState({ connecting: true });
  openModal(loginModal);
  loginRun += 1;
  await pollLogin(name, loginRun, 'POST');
}

async function pollLogin(name, run, method = 'GET', failures = 0) {
  // The modal may have been closed or opened again meanwhile.
  const isOpen = () => loginBankName === name && loginRun === run;
  const later = (next, failed) =>
    setTimeout(() => {
      if (isOpen()) pollLogin(name, run, next, failed);
    }, 1500);
  try {
    const state = await api(`/banks/${encodeURIComponent(name)}/login`, {
      method,
    });
    if (!isOpen()) return;
    if (state.connected && !state.error) {
      closeModals();
      showToast(t('Bank connected'));
      await refreshAll();
      return;
    }
    showLoginState(state);
    if (state.connecting) later('GET', 0);
    else await refreshAll();
  } catch (error) {
    if (!isOpen()) return;
    // The login goes on in Mypay while the connection to this page is cut. Starting one that
    // already runs changes nothing.
    if ((method === 'GET' || error.offline) && failures < 4) later(method, failures + 1);
    else showLoginState({ error: error.message });
  }
}

function showLoginState({ connecting, challenge, error }) {
  const needsCode = Boolean(challenge) && challenge.kind !== 'approve';
  $('#login-message').textContent =
    translateMessage(challenge?.message) ||
    (connecting ? t('Contacting the bank…') : '');
  loginForm.classList.toggle('hidden', !needsCode);
  $('#login-error').textContent = translateMessage(error) || '';
  $('#login-error').classList.toggle('hidden', !error);
  // Polling must not wipe a code that is being typed.
  if (loginChallengeId === (challenge?.id || null)) return;
  loginChallengeId = challenge?.id || null;
  loginForm.reset();
  const image = $('#login-image');
  image.classList.toggle('hidden', !challenge?.image);
  if (challenge?.image) image.src = challenge.image;
  if (needsCode) $('#login-value').focus();
}

loginForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const submit = loginForm.querySelector('button[type="submit"]');
  submit.disabled = true;
  try {
    await api(`/banks/${encodeURIComponent(loginBankName)}/login/answer`, {
      method: 'POST',
      body: JSON.stringify({
        id: loginChallengeId,
        value: $('#login-value').value.trim(),
      }),
    });
    typed = false;
  } catch (error) {
    showToast(error.message);
  } finally {
    submit.disabled = false;
  }
});

// ---------- Orders ----------
let orderBefore = [''];
let orderNext = '';
let orderSeq = 0;
const orderStatus = { pending:t('Pending'), success:t('Paid'), expired:t('Expired'), failed:t('Check failed') };
const orderPeriod = periodPicker($('#orders-period'), '', resetOrders);
function orderFilters() {
  return new URLSearchParams({ site: $('#orders-site').value, query: $('#orders-query').value.trim(), status: $('#orders-status').value, ...orderPeriod.range() });
}
function resetOrders() {
  orderBefore = [''];
  loadOrders();
}
async function loadOrders() {
  const seq = ++orderSeq;
  const params = orderFilters();
  if (orderBefore.at(-1)) params.set('before', orderBefore.at(-1));
  try {
    const result = await api('/orders?' + params);
    if (seq !== orderSeq) return;
    const page = result.slice(0,50);
    orderNext = page.at(-1)?.cursor;
    $('#orders-next').disabled = result.length <= 50;
    $('#orders-prev').disabled = orderBefore.length === 1;
    $('#orders-count').textContent = t('Page {} · {} orders',orderBefore.length,page.length);
    $('#orders-empty').classList.toggle('hidden',page.length > 0);
    setHtml($('#orders-rows'),page.map((r) => {
      const review = r.review && role !== 'staff' ?
        `<button class="btn small review-link" data-review-order="${escapeHtml(r.code)}">${t('Needs review')}</button>` : '';
      return `<tr>
        <td><strong>${escapeHtml(r.code)}</strong><small>${escapeHtml(r.id)}</small>
        <small>${escapeHtml(r.transaction || '')}</small></td>
        <td>${formatDate(r.created)}</td>
        <td>${escapeHtml(r.gateway)}${r.simulated ? ' · '+t('Simulated') : ''}</td>
        <td><span class="status ${r.status==='success'?'ready':''}">${orderStatus[r.status]}</span>${review}</td>
        <td class="right">${formatMoney(r.amount)}<small>${r.received == null ? '—' : formatMoney(r.received)}</small></td>
        </tr>`;
    }).join(''));
  } catch (e) { showToast(e.message); }
}
$('#orders-status').onchange = resetOrders;
let orderTimer;
$('#orders-query').oninput = () => { clearTimeout(orderTimer); orderTimer = setTimeout(resetOrders,250); };
$('#orders-next').onclick = () => { if (orderNext) { orderBefore.push(orderNext); loadOrders(); } };
$('#orders-prev').onclick = () => { if (orderBefore.length > 1) orderBefore.pop(); loadOrders(); };
$('#orders-export').onclick = async () => {
  try {
    const response = await request(apiBase + '/orders.xlsx?' + orderFilters());
    if (!response.ok) throw new Error(translateMessage((await response.json()).message));
    const a = document.createElement('a');
    a.href = URL.createObjectURL(await response.blob());
    a.download = 'mypay-orders.xlsx';
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 30000);
  } catch (error) { showToast(error.message); }
};
$('#orders-rows').onclick = (event) => {
  const button = event.target.closest('[data-review-order]');
  if (!button) return;
  $('#review-code').value = button.dataset.reviewOrder;
  $('#review-view').value = 'open';
  reviewBefore = '';
  $('#review-panel').open = true;
  setPage('transactions');
  $('#review-panel').scrollIntoView();
};
$('#flow-unit').onchange = refreshAll;

// ---------- Payment review ----------
let reviewBefore = '';
let nextReview = '';
let reviewSequence = 0;
const reviewLabels = {
  underpaid: t('Underpaid'), overpaid: t('Overpaid'), late_payment: t('Late payment'),
  duplicate: t('Additional transfer'), invalid_time: t('Check transfer time'),
  ambiguous: t('Multiple order codes'), approve: t('Approved'),
  dismiss: t('Dismissed'), superseded: t('Assigned to another order'),
};
async function loadReviews() {
  if (!$('#review-panel').open) return;
  const seq = ++reviewSequence;
  const history = $('#review-view').value === 'history';
  try {
    const items = await api('/reviews?' + new URLSearchParams({history, before: reviewBefore, code: $('#review-code').value.trim()}));
    if (seq !== reviewSequence) return;
    nextReview = items.at(-1)?.id || '';
    $('#review-more').disabled = items.length < 100;
    $('#review-first').disabled = !reviewBefore;
    $('#review-empty').classList.toggle('hidden', items.length > 0);
    setHtml($('#review-rows'), items.map(({id, order, payment, reason, decision, actor, note, decided}) => {
      const approve = order.status === 'success' ? '' :
        `<button class="btn small primary" data-decision="approve">${t('Mark paid')}</button>`;
      const actions = decision
        ? `${reviewLabels[decision]} · ${escapeHtml(actor)}<br>${formatDate(decided)}<br>${escapeHtml(note)}`
        : `${approve}<button class="btn small" data-decision="dismiss">${t('Dismiss')}</button>`;
      return `<tr data-review="${id}">
        <td><strong>${escapeHtml(order.code)}</strong><br>${reviewLabels[reason]}<br>
        <small>${t('Expires')} ${formatDate(order.expiresAt)}</small></td>
        <td class="content">${escapeHtml(payment.gate)} · ${escapeHtml(payment.account_receiver)}<br>
        ${escapeHtml(payment.transaction_id)} · ${formatDate(payment.date)}<br>${escapeHtml(payment.content)}</td>
        <td>${formatMoney(order.amount)}<br><strong>${formatMoney(payment.amount)}</strong></td>
        <td class="content">${actions}</td></tr>`;
    }).join(''));
  } catch (error) { showToast(error.message); }
}
$('#review-panel').addEventListener('toggle', loadReviews);
$('#review-code').oninput = $('#review-view').onchange = $('#review-first').onclick = () => { reviewBefore = ''; loadReviews(); };
$('#review-more').onclick = () => { reviewBefore = nextReview; loadReviews(); };
$('#review-rows').onclick = async (event) => {
  const button = event.target.closest('button[data-decision]');
  if (!button) return;
  const row = button.closest('tr');
  const decision = button.dataset.decision;
  const note = prompt((decision === 'approve' ? t('Mark paid') : t('Dismiss')) +
    ' · ' + row.querySelector('strong').textContent + '\n' + t('Give a reason for this decision'));
  if (!note?.trim()) return;
  button.disabled = true;
  try {
    await api('/reviews/' + row.dataset.review, {
      method: 'POST', body: JSON.stringify({decision, note: note.trim()}),
    });
    showToast(t('Decision saved'));
  } catch (error) { showToast(error.message); }
  finally { button.disabled = false; await loadReviews(); }
};

// ---------- Transactions ----------
async function loadTransactions() {
  loadReviews();
  const search = ++lastSearch;
  const query = $('#transaction-search').value.trim();
  const gate = $('#transaction-bank-filter').value;
  const params = new URLSearchParams({ limit: '500' });
  if (query) params.set('query', query);
  if (gate) params.set('gate', gate);
  for (const [key, day] of Object.entries(transactionPeriod.range())) {
    params.set(key, day);
  }
  try {
    const transactions = await api(`/transactions?${params}`);
    if (search !== lastSearch) return;
    // Fake money only counts when asked for.
    const counted = transactions.filter(
      (payment) => payment.gate !== 'TEST' || gate === 'TEST',
    );
    const amount = formatMoney(
      counted.reduce((sum, payment) => sum + payment.amount, 0),
    );
    $('#transactions-summary').textContent =
      transactions.length < 500
        ? t('{} transactions, {} in total', transactions.length, amount)
        : t('The newest 500 transactions, {} in total', amount);
    const html = transactions
      .map(
        (payment) => `
        <tr>
          <td>${formatDate(payment.date)}</td>
          <td><span class="status ready">${escapeHtml(
            bankName(payment.gate),
          )}</span></td>
          <td class="content">${escapeHtml(payment.content)}</td>
          <td>${escapeHtml(payment.account_receiver)}</td>
          <td>${escapeHtml(payment.transaction_id)}</td>
          <td class="right">+${formatMoney(payment.amount)}</td>
        </tr>`,
      )
      .join('');
    setHtml($('#transactions-body'), html);
    $('#transactions-empty').classList.toggle(
      'hidden',
      transactions.length > 0,
    );
  } catch (error) {
    if (search === lastSearch) showToast(error.message);
  }
}

// ---------- Webhooks ----------
/** Whether the token travels unencrypted beyond this computer and the home network. */
function isUnencrypted(address) {
  if (!/^http:/i.test(address)) return false;
  let host;
  try {
    host = new URL(address).hostname;
  } catch {
    return false;
  }
  return !(
    /^[^.:]+$|\.(local|localhost|internal|lan|home|test)$/.test(host) ||
    // Only digits up to the end: 10.shop.example is a name on the internet.
    /^(10|127|192\.168|169\.254|172\.(1[6-9]|2\d|3[01])|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.[\d.]+$/.test(
      host,
    ) ||
    /^\[(::1|f[cd].*|fe80.*)\]$/.test(host)
  );
}

function renderWebhooks() {
  const html = webhooks.length
    ? webhooks
        .map(
          (webhook) => `
          <article class="card">
            <div class="item-head">
              <div class="item-title">
                <span class="bank-badge">
                  <svg viewBox="0 0 24 24" width="20" height="20"><path d="M10 14a4 4 0 0 1 0-5.7l2.6-2.6a4 4 0 0 1 5.7 5.7l-1.3 1.3" /><path d="M14 10a4 4 0 0 1 0 5.7l-2.6 2.6a4 4 0 0 1-5.7-5.7l1.3-1.3" /></svg>
                </span>
                <div>
                  <h3>${escapeHtml(webhook.name)} ${webhook.signed ? '<span class="chip-ok">HMAC</span>' : ''}</h3>
                  <p title="${escapeHtml(webhook.url)}">${escapeHtml(
                    webhook.url,
                  )}</p>
                </div>
              </div>
            </div>
            <div class="meta">
              <div><span>${t('Description regex')}</span><strong><code>${escapeHtml(
                webhook.contentRegex,
              )}</code></strong></div>
              <div><span>${t('Account regex')}</span><strong><code>${escapeHtml(
                webhook.accountRegex,
              )}</code></strong></div>
              <div class="wide"><span>${t('Token')}</span><strong>${
                webhook.tokenConfigured ? t('Set (hidden)') : t('Not set')
              }</strong></div>
            </div>
            ${
              isUnencrypted(webhook.url)
                ? `<p class="form-error">${t('This address uses http://, so anyone on the way can read the token. Use https:// instead.')}</p>`
                : ''
            }
            <div class="item-foot">
              <button class="btn primary small" data-webhook-test="${escapeHtml(
                webhook.name,
              )}" type="button">${t('Send test')}</button>
              <div class="actions">
                <button class="btn ghost small" data-webhook-edit="${escapeHtml(
                  webhook.name,
                )}" type="button">${t('Edit')}</button>
                <button class="btn danger small" data-webhook-delete="${escapeHtml(
                  webhook.name,
                )}" type="button">${t('Delete')}</button>
              </div>
            </div>
          </article>`,
        )
        .join('')
    : `<article class="card empty-card"><p class="empty">${t('No webhooks yet. Press “Add webhook” to be notified about transactions.')}</p></article>`;
  setHtml($('#webhooks-grid'), html);
}

function openWebhookModal(name) {
  const webhook = name ? webhooks.find((item) => item.name === name) : null;
  editingWebhookName = webhook?.name || null;
  webhookForm.reset();
  $('#webhook-form-error').classList.add('hidden');
  $('#webhook-modal-title').textContent = webhook
    ? t('Edit {}', webhook.name)
    : t('Add webhook');
  $('#webhook-name').readOnly = Boolean(webhook);
  $('#webhook-token').required = !webhook;
  $('#webhook-token').placeholder = webhook
    ? t('Leave empty to keep the current token')
    : '';
  if (webhook) {
    webhookForm.elements.name.value = webhook.name;
    webhookForm.elements.url.value = webhook.url;
    webhookForm.elements.contentRegex.value = webhook.contentRegex;
    webhookForm.elements.accountRegex.value = webhook.accountRegex;
  } else {
    generateToken();
  }
  openModal(webhookModal);
  (webhook ? webhookForm.elements.url : webhookForm.elements.name).focus();
}

function generateToken() {
  const bytes = crypto.getRandomValues(new Uint8Array(24));
  $('#webhook-token').value = Array.from(bytes, (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
}

webhookForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const payload = Object.fromEntries(new FormData(webhookForm));
  const wasEditing = Boolean(editingWebhookName);
  let saved;
  await submitForm(webhookForm, '#webhook-form-error', async () => {
    saved = await api(
      wasEditing
        ? `/webhooks/${encodeURIComponent(editingWebhookName)}`
        : '/webhooks',
      {
        method: wasEditing ? 'PATCH' : 'POST',
        body: JSON.stringify(payload),
      },
    );
  });
  if (saved) {
    showToast(
      wasEditing
        ? t('Webhook updated')
        : t('Webhook added. Remember to save the token.'),
    );
  }
});

async function testWebhook(button) {
  button.textContent = t('Sending…');
  try {
    const result = await api(
      `/webhooks/${encodeURIComponent(button.dataset.webhookTest)}/test`,
      {
        method: 'POST',
      },
    );
    showToast(
      result.ok
        ? t('Success: HTTP {} ({} ms)', result.status, result.ms)
        : t(
            'Failed: {}',
            result.status >= 400
              ? `HTTP ${result.status}`
              : translateMessage(result.error),
          ),
      4000,
    );
  } catch (error) {
    showToast(error.message);
  } finally {
    button.textContent = t('Send test');
  }
}

async function deleteWebhook(name) {
  if (
    !window.confirm(t('Delete webhook "{}"? This cannot be undone.', name))
  )
    return;
  try {
    await api(`/webhooks/${encodeURIComponent(name)}`, { method: 'DELETE' });
    showToast(t('Webhook deleted'));
    await refreshAll();
  } catch (error) {
    showToast(error.message);
  }
}

// ---------- Notifications ----------
const botTypes = {
  TELEGRAM: ['Telegram', '<path d="M21 4 3 11l6 2.5L17 8l-6 7 6 4.5z" /><path d="M9 13.5V19l3-3" />'],
  DISCORD: ['Discord', '<path d="M5 5h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-7l-4 3.5V17H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z" /><path d="M9 11h.01M15 11h.01" />'],
  EMAIL: ['Email', '<rect x="3" y="5" width="18" height="14" rx="2" /><path d="m4 7 8 6 8-6" />'],
};

botForm.elements.reportHour.append(
  ...Array.from({ length: 24 }, (_, hour) => new Option(`${hour}:00`, hour)),
);

function botTarget(bot) {
  if (bot.type === 'EMAIL') return bot.mail.to.join(', ');
  if (bot.type === 'DISCORD') return t('Channel of the webhook');
  return bot.chatName || bot.chatId;
}

function botEvents(bot) {
  const events = [];
  if (bot.payments) {
    events.push(
      bot.minAmount
        ? t('Payments from {}', formatMoney(bot.minAmount))
        : t('Payments'),
    );
  }
  if (bot.alerts) events.push(t('Bank errors'));
  if (bot.reportHour !== null) {
    events.push(t('Report at {}', `${bot.reportHour}:00`));
  }
  return events.join(', ') || t('Nothing');
}

function renderBots() {
  const html = bots.length
    ? bots
        .map((bot) => {
          const name = escapeHtml(bot.name);
          const [label, icon] = botTypes[bot.type];
          return `
          <article class="card">
            <div class="item-head">
              <div class="item-title">
                <span class="bank-badge">
                  <svg viewBox="0 0 24 24" width="20" height="20">${icon}</svg>
                </span>
                <div>
                  <h3>${label}</h3>
                  <p>${name}</p>
                </div>
              </div>
              <label class="switch" title="${t('Turn on or off')}">
                <input type="checkbox" data-bot-toggle="${name}" ${
                  bot.enabled ? 'checked' : ''
                } aria-label="${t('Turn on {}', name)}" />
                <span></span>
              </label>
            </div>
            <div class="meta">
              <div class="wide"><span>${t('Sent to')}</span><strong>${escapeHtml(
                botTarget(bot),
              )}</strong></div>
              <div class="wide"><span>${t('Tells about')}</span><strong>${escapeHtml(
                botEvents(bot),
              )}</strong></div>
            </div>
            <div class="item-foot">
              <button class="btn primary small" data-bot-test="${name}" type="button">${t('Send test')}</button>
              <div class="actions">
                <button class="btn ghost small" data-bot-edit="${name}" type="button">${t('Edit')}</button>
                <button class="btn danger small" data-bot-delete="${name}" type="button">${t('Delete')}</button>
              </div>
            </div>
          </article>`;
        })
        .join('')
    : `<article class="card empty-card"><p class="empty">${t('Nobody is notified yet. Choose Telegram, Discord or email above.')}</p></article>`;
  setHtml($('#bots-grid'), html);
}

function openBotModal(name, type) {
  editingBot = name ? bots.find((bot) => bot.name === name) : null;
  const kind = editingBot?.type || type;
  const fields = botForm.elements;
  botForm.reset();
  forgetChat();
  botForm.dataset.type = kind;
  $('#bot-form-error').classList.add('hidden');
  $('#bot-more').open = false;
  $('#bot-modal-title').textContent = editingBot
    ? t('Edit {}', editingBot.name)
    : t('Connect {}', botTypes[kind][0]);
  // Fields of the other kinds must not stop the form from being sent.
  botForm.querySelectorAll('[data-for]').forEach((part) => {
    part.disabled = !part.dataset.for.split(' ').includes(kind);
  });
  const keep = editingBot ? t('Leave empty to keep the current one') : '';
  fields.telegramToken.placeholder = keep || '123456789:AAF…';
  fields.discordUrl.placeholder = keep || 'https://discord.com/api/webhooks/…';
  fields.password.placeholder = keep;
  for (const input of [fields.telegramToken, fields.discordUrl, fields.password]) {
    input.required = !editingBot;
  }
  fields.name.readOnly = Boolean(editingBot);
  fields.language.value = prefs.get('lang');
  if (editingBot) {
    const { mail } = editingBot;
    for (const key of ['name', 'chatId', 'language', 'contentRegex', 'accountRegex']) {
      fields[key].value = editingBot[key];
    }
    fields.minAmount.value = editingBot.minAmount || '';
    fields.reportHour.value = editingBot.reportHour ?? -1;
    fields.payments.checked = editingBot.payments;
    fields.alerts.checked = editingBot.alerts;
    if (mail) {
      for (const key of ['address', 'username', 'host', 'port']) {
        fields[key].value = mail[key] ?? '';
      }
      fields.to.value = mail.to.join(', ');
    }
  }
  botLink = null;
  $('#bot-link').classList.add('hidden');
  $('#bot-relink').classList.toggle('hidden', !editingBot);
  updateMailHelp();
  openModal(botModal);
  ({ TELEGRAM: fields.telegramToken, DISCORD: fields.discordUrl, EMAIL: fields.address })[kind].focus();
}

/** What was connected belongs to another chat. Resetting a form does not empty hidden fields. */
function forgetChat() {
  botForm.elements.chatName.value = '';
  botForm.elements.adminId.value = '';
}

const isGmail = () =>
  /@(gmail|googlemail)\.com$/i.test(botForm.elements.address.value.trim()) ||
  botForm.elements.host.value.trim() === 'smtp.gmail.com';

function updateMailHelp() {
  $('#mail-password-label').textContent = isGmail()
    ? t('Gmail app password (16 letters)')
    : t('Password of the mailbox');
  $('#mail-gmail-help').classList.toggle('hidden', !isGmail());
  $('#mail-other-help').classList.toggle('hidden', isGmail());
}

// The bot tells Mypay which chat its owner opened, so nobody looks up a chat id.
let botLink = null;

async function startBotLink() {
  const token = botForm.elements.telegramToken.value.trim();
  const link = {};
  botLink = link;
  const message = $('#bot-link-message');
  $('#bot-link').classList.remove('hidden');
  $('#bot-link-actions').classList.add('hidden');
  message.textContent = t('Checking the token…');
  try {
    const { username, url, groupUrl, code } = await api('/telegram-link', {
      method: 'POST',
      body: JSON.stringify({
        token,
        name: editingBot?.name,
        language: botForm.elements.language.value,
      }),
    });
    if (botLink !== link) return;
    $('#bot-link-chat').href = url;
    $('#bot-link-group').href = groupUrl;
    $('#bot-link-code').textContent = code;
    $('#bot-link-actions').classList.remove('hidden');
    const found = t('Found @{}. Open it and press Start, then come back here.', username);
    let failures = 0;
    while (botLink === link) {
      const { chat, error } = await api(`/telegram-link/${code}`).then(
        (state) => {
          failures = 0;
          return state;
        },
        // The connection may only be cut briefly.
        (reason) => {
          failures += 1;
          if (failures === 5) throw reason;
          return {};
        },
      );
      if (botLink !== link) return;
      if (chat) {
        for (const key of ['chatId', 'chatName', 'adminId']) {
          botForm.elements[key].value =
            { chatId: chat.id, chatName: chat.name, adminId: chat.adminId }[key] ?? '';
        }
        $('#bot-link-actions').classList.add('hidden');
        message.textContent = t('Connected to {}. Press “Save”.', chat.name);
        return;
      }
      message.textContent = translateMessage(error) || found;
      await new Promise((resolve) => setTimeout(resolve, 2000));
    }
  } catch (error) {
    if (botLink === link) message.textContent = error.message;
  }
}

botForm.elements.telegramToken.addEventListener('input', (event) => {
  botLink = null;
  $('#bot-link').classList.add('hidden');
  if (/^\d+:[\w-]{30,}$/.test(event.target.value.trim())) startBotLink();
});
$('#bot-relink').addEventListener('click', startBotLink);
botForm.elements.chatId.addEventListener('input', forgetChat);
// The browser cannot show what is wrong with a field that is folded away.
$('#bot-more').addEventListener('invalid', ({ currentTarget }) => (currentTarget.open = true), true);
// Another mailbox has another username, and one of another domain another server.
botForm.elements.address.addEventListener('change', ({ target }) => {
  const mail = editingBot?.mail;
  if (!mail) return;
  const domain = (address) => address.split('@')[1]?.toLowerCase();
  for (const key of ['username', 'host', 'port']) {
    const field = botForm.elements[key];
    const stored = String(mail[key] ?? '');
    const fits =
      target.value === mail.address ||
      (key !== 'username' && domain(target.value) === domain(mail.address));
    if (fits) field.value ||= stored;
    else if (field.value === stored) field.value = '';
  }
  updateMailHelp();
});
for (const name of ['address', 'host']) {
  botForm.elements[name].addEventListener('input', updateMailHelp);
}

botForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const fields = botForm.elements;
  const { type } = botForm.dataset;
  const payload = Object.fromEntries(new FormData(botForm));
  payload.type = type;
  payload.token =
    { TELEGRAM: payload.telegramToken, EMAIL: payload.password }[type];
  payload.payments = fields.payments.checked;
  payload.alerts = fields.alerts.checked;
  payload.minAmount = Number(payload.minAmount) || 0;
  payload.reportHour = Number(payload.reportHour);
  payload.port = Number(payload.port) || undefined;
  const editing = editingBot;
  let saved;
  await submitForm(botForm, '#bot-form-error', async () => {
    saved = await api(
      editing ? `/bots/${encodeURIComponent(editing.name)}` : '/bots',
      {
        method: editing ? 'PATCH' : 'POST',
        body: JSON.stringify(payload),
      },
    );
  });
  if (!saved) return;
  if (editing) showToast(t('Changes saved'));
  else await testBot(saved.name);
});

async function testBot(name) {
  showToast(t('Sending a test message…'));
  try {
    const { ok, error } = await api(`/bots/${encodeURIComponent(name)}/test`, {
      method: 'POST',
    });
    showToast(
      ok
        ? t('Test message sent, check that it arrived')
        : t('Failed: {}', translateMessage(error)),
      6000,
    );
  } catch (error) {
    showToast(error.message);
  }
}

async function toggleBot(input) {
  try {
    await api(`/bots/${encodeURIComponent(input.dataset.botToggle)}`, {
      method: 'PATCH',
      body: JSON.stringify({ enabled: input.checked }),
    });
    showToast(input.checked ? t('Turned on') : t('Turned off'));
    await refreshAll();
  } catch (error) {
    input.checked = !input.checked;
    showToast(error.message);
  }
}

async function deleteBot(name) {
  if (!window.confirm(t('Delete "{}"? This cannot be undone.', name))) return;
  try {
    await api(`/bots/${encodeURIComponent(name)}`, { method: 'DELETE' });
    showToast(t('Deleted'));
    await refreshAll();
  } catch (error) {
    showToast(error.message);
  }
}

// ---------- Settings ----------
const settingsForm = $('#settings-form');
const intervalText = (seconds) => {
  if (seconds === 60) return t('Every minute');
  return seconds % 60
    ? t('Every {} seconds', seconds)
    : t('Every {} minutes', seconds / 60);
};

/** Fills a select, keeping a value set by hand in .env or config.yml. */
function setIntervals(select, seconds, value, first = []) {
  const all = [...new Set(value ? [...seconds, value] : seconds)];
  select.replaceChildren(
    ...first,
    ...all.sort((a, b) => a - b).map((item) => new Option(intervalText(item), item)),
  );
  select.value = value ?? '';
}

function renderSettings({ version, scan, simulator }) {
  $('#about-version').textContent = version;
  $('#setting-simulator').checked = simulator;
  const { order_interval_in_sec, continuous, continuous_interval_in_sec } = scan;
  setIntervals(
    settingsForm.elements.order,
    [3, 5, 10, 15, 30, 60],
    order_interval_in_sec,
    order_interval_in_sec ? [] : [new Option(t('Off'), 0)],
  );
  if (!order_interval_in_sec) settingsForm.elements.order.value = '0';
  settingsForm.elements.continuous.checked = continuous;
  setIntervals(
    settingsForm.elements.continuousInterval,
    [10, 30, 60, 120, 300, 600, 1800],
    continuous_interval_in_sec,
    [new Option(t('Default (10 seconds)'), '')],
  );
  updateSettingsFields();
  // Only now does the form hold what the server has.
  settingsForm.querySelector('button[type="submit"]').disabled = false;
}

function updateSettingsFields() {
  settingsForm.elements.continuousInterval.disabled =
    !settingsForm.elements.continuous.checked;
}

$('#change-password').addEventListener('submit', async (event) => {
  event.preventDefault();
  const form = event.currentTarget;
  const { current, newPassword, confirmPassword, otp } = form.elements;
  const button = form.querySelector('button');
  const errorText = $('#change-error');
  errorText.classList.add('hidden');
  button.disabled = true;
  try {
    if (newPassword.value !== confirmPassword.value) throw new Error(t('Passwords do not match'));
    await api('/password', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', 'X-Mypay-OTP': otp.value.trim() },
      body: JSON.stringify({ current: current.value, newPassword: newPassword.value }),
    });
    form.reset();
    location.replace('/login');
  } catch (error) {
    otp.value = '';
    errorText.textContent = error.message;
    errorText.classList.remove('hidden');
  } finally {
    button.disabled = false;
  }
});

async function loadSettings() {
  // A late answer must not replace what is being chosen.
  const load = ++lastSettings;
  settingsForm.inert = true;
  try {
    const settings = await api('/settings');
    if (load === lastSettings) renderSettings(settings);
  } catch (error) {
    showToast(error.message);
  } finally {
    if (load === lastSettings) settingsForm.inert = false;
  }
}

settingsForm.elements.continuous.addEventListener('change', updateSettingsFields);
settingsForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const { order, continuous, continuousInterval } = settingsForm.elements;
  const submit = settingsForm.querySelector('button[type="submit"]');
  submit.disabled = true;
  try {
    renderSettings(
      await api('/settings/scan', {
        method: 'PUT',
        body: JSON.stringify({
          order_interval_in_sec: Number(order.value),
          continuous: continuous.checked,
          continuous_interval_in_sec: Number(continuousInterval.value) || null,
        }),
      }),
    );
    showToast(t('Settings saved'));
  } catch (error) {
    showToast(error.message);
  } finally {
    submit.disabled = false;
  }
});

document.querySelectorAll('[data-pref]').forEach((input) => {
  const key = input.dataset.pref;
  if (input.type === 'radio') input.checked = input.value === prefs.get(key);
  else {
    setIntervals(input, [5, 15, 30, 60, 300], undefined, [new Option(t('Off'), 0)]);
    input.value = prefs.get(key);
  }
  input.addEventListener('change', () => {
    prefs.set(key, input.value);
    if (key === 'theme') applyTheme();
    if (key === 'refresh') scheduleRefresh();
    if (key === 'lang') {
      // Come back to this page in the new language.
      location.hash = 'settings';
      location.reload();
    }
  });
});

let refreshTimer;
function scheduleRefresh() {
  liveUpdates();
  clearInterval(refreshTimer);
  const seconds = Number(prefs.get('refresh'));
  if (!seconds) return;
  refreshTimer = setInterval(() => {
    // Not while nobody looks, under an open form, or during another one.
    const busy = modalIsOpen() || $('#refresh-button').matches('.spinning');
    if (!document.hidden && !busy) refreshAll();
  }, seconds * 1000);
}

// ---------- Shared ----------
const modalIsOpen = () => Boolean($('.modal-backdrop:not(.hidden)'));
/** Counts what opens and closes a dialog, to know whether it is still the same one. */
let modalChanges = 0;
let opener = null;

function openModal(modal) {
  modalChanges += 1;
  opener = document.activeElement;
  modal.classList.remove('hidden');
  // Neither the keyboard nor a screen reader gets behind the dialog.
  $('.app').inert = true;
  modal.querySelector('[data-close-modal]').focus();
}

async function submitForm(form, errorSelector, send) {
  const changes = modalChanges;
  const errorElement = $(errorSelector);
  const submit = form.querySelector('button[type="submit"]');
  errorElement.classList.add('hidden');
  submit.disabled = true;
  try {
    await send();
    // Meanwhile this dialog may have been closed and another one opened.
    if (changes === modalChanges) closeModals();
    await refreshAll();
  } catch (error) {
    if (changes !== modalChanges) return showToast(error.message);
    errorElement.textContent = error.message;
    errorElement.classList.remove('hidden');
  } finally {
    submit.disabled = false;
  }
}

function closeModals() {
  modalChanges += 1;
  typed = false;
  stopDeviceSearch();
  bankModal.classList.add('hidden');
  webhookModal.classList.add('hidden');
  botModal.classList.add('hidden');
  botLink = null;
  editingBot = null;
  loginModal.classList.add('hidden');
  loginBankName = null;
  editingBankName = null;
  editingWebhookName = null;
  $('.app').inert = false;
  if (opener?.isConnected) opener.focus({ preventScroll: true });
  opener = null;
}

/** For Escape and a click beside the form, which are easily made by mistake. */
function dismissModals() {
  if (!typed || window.confirm(t('Discard what you entered?'))) closeModals();
}

function currentPage() {
  return (
    document.querySelector('.rail-item.active')?.dataset.page || 'overview'
  );
}

const narrowMenu = window.matchMedia('(max-width: 960px)');
const menuToggle = $('#menu-toggle');
function showMenu(open) {
  const drawer = narrowMenu.matches && open;
  $('#navigation').hidden = !open;
  $('#menu-shade').hidden = !drawer;
  $('.app').classList.toggle('menu-open', open);
  menuToggle.setAttribute('aria-expanded', String(open));
  $('main').inert = drawer;
  $('.top-actions').inert = drawer;
}
menuToggle.addEventListener('click', () => showMenu($('#navigation').hidden));
$('#menu-shade').addEventListener('click', () => showMenu(false));
narrowMenu.addEventListener('change', () => showMenu(!narrowMenu.matches));
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !$('#menu-shade').hidden) {
    showMenu(false);
    menuToggle.focus();
  }
});
showMenu(!narrowMenu.matches);

function setPage(page) {
  if (role !== 'admin' && !['orders','overview','transactions'].includes(page)) return;
  if (page !== 'settings') {
    $('#change-password').reset();
    $('#change-error').classList.add('hidden');
  }
  if (page !== 'customers') closeSiteResult();
  if (page === 'customers') reloadCustomers();
  if (page === 'orders') loadOrders();
  document.querySelectorAll('.rail-item[data-page]').forEach((item) => {
    item.classList.toggle('active', item.dataset.page === page);
  });
  document.querySelectorAll('.page').forEach((section) => {
    section.classList.toggle('active', section.id === `page-${page}`);
  });
  if (narrowMenu.matches) showMenu(false);
  $('#page-title').textContent = $('.rail-item.active span').textContent;
  $('#page-subtitle').textContent = subtitles[page];
  if (page === 'transactions') loadTransactions();
  if (page === 'settings') loadSettings();
  window.scrollTo({ top: 0 });
}

let ownerTypesCaptcha = false;
async function loadIdentity() {
  try {
    const { user, simulator, captchaService, ...login } = await api('/me');
    role = login.role || 'admin';
    document.querySelectorAll('[data-page="customers"],[data-open-page="customers"]').forEach(el =>
      el.classList.toggle('hidden', isDemo || role !== 'admin'));
    if (!isDemo && role === 'admin') loadSites().catch(e => showToast(e.message));
    $('#orders-export').classList.toggle('hidden',role === 'staff' || isDemo);
    $('#review-panel').classList.toggle('hidden', role === 'staff');
    if (role !== 'admin') {
      document.querySelectorAll('[data-page], [data-open-page]').forEach((el) => {
        if (!['orders','overview','transactions'].includes(el.dataset.page || el.dataset.openPage)) el.classList.add('hidden');
      });
      setPage('orders');
    }
    ownerTypesCaptcha = !captchaService;
    renderConnectInfo(login);
    $('#change-password').classList.toggle('hidden', isDemo || role !== 'admin' || !login.passwordLogin);
    $('#change-otp').classList.toggle('hidden', !login.requiresOtp);
    $('#change-password').elements.otp.required = Boolean(login.requiresOtp);
    $('#setting-simulator').checked = simulator;
    $('#simulator-banner').classList.toggle('hidden', !simulator);
    $('#simulator-form').classList.toggle('hidden', !simulator || role !== 'admin');
    const name = user.includes('@') ? user.split('@')[0] : user;
    $('#greeting').textContent = t('Hello, {}!', name);
    $('#profile-name').textContent = name;
    $('#profile-email').textContent = user;
    $('#avatar').textContent = name.charAt(0);
    $('#avatar').title = user;
    $('#profile-avatar').textContent = name.charAt(0);
  } catch (error) {
    showToast(error.message);
  }
}

/** A complete task for an AI tool. The website never has to reach Mypay. */
function renderPrompt() {
  const bank = banks.find((item) => item.enabled) || banks[0];
  const account = bank
    ? `${bank.bankId}-${encodeURIComponent(bank.account)}`
    : '<BANK_BIN>-<ACCOUNT_NUMBER>';
  const name = bank?.accountName ? `&accountName=${encodeURIComponent(bank.accountName)}` : '';
  const text = [
    t('Add VietQR bank transfer payments to this website. A program named Mypay watches my bank account and sends a webhook to my website for every incoming transfer. My website cannot call Mypay.'),
    '',
    `1. ${t('When a customer orders, calculate the price on the server and store a pending order with a unique code: PAY followed by 10 random letters and digits (A-Z, 0-9).')}`,
    `2. ${t('Show this QR image with the amount and the code of the order, and also show both as text:')}`,
    `   https://img.vietqr.io/image/${account}-compact2.png?amount=AMOUNT&addInfo=CODE${name}`,
    `3. ${t('Create the route POST /api/mypay. Mypay sends this JSON:')}`,
    '   {"token":"...","payment":{"transaction_id":"...","content":"CK PAY7K2M9XQAB1","amount":50000,"date":"2026-12-25T08:03:00.000Z","gate":"VCBBANK","account_receiver":"0123456789"}}',
    `4. ${t('Compare token with the environment variable MYPAY_WEBHOOK_TOKEN in constant time. Answer 401 if it is wrong.')}`,
    `5. ${t('Convert content to upper case, keep only A-Z and 0-9, then find a pending order whose code is in it and whose amount is exactly the same.')}`,
    `6. ${t('Store transaction_id with a UNIQUE constraint. Mark the order as paid with one UPDATE that also checks that it is still pending, and deliver only if that changed a row. Answer 200 even if no order matches.')}`,
    `7. ${t('The payment page asks my own server for the status every 3 seconds. Never mark an order as paid because the browser says so.')}`,
    `8. ${t('Keep the token out of the browser code and out of git.')}`,
    '',
    t('When you are done, tell me the full webhook address to enter in Mypay, where to set MYPAY_WEBHOOK_TOKEN, and how to test it with a fake transaction from the Mypay simulator.'),
    t('Also remind me to keep “Scan all the time” on in the settings of Mypay, because Mypay does not know when an order is waiting.'),
  ].join('\n');
  // Not while the text is being selected: a refresh would drop the selection.
  if ($('#website-prompt').textContent !== text) $('#website-prompt').textContent = text;
}

async function copyText(selector) {
  try {
    await navigator.clipboard.writeText($(selector).textContent);
    showToast(t('Copied'));
  } catch {
    showToast(t('Could not copy, select the text and press Ctrl+C'));
  }
}

function renderConnectInfo({ passwordLogin, loginDisabled }) {
  const url = `${location.origin}/mcp`;
  $('#mcp-url').textContent = url;
  if (passwordLogin) {
    $('#mcp-help').textContent =
      t('Clients send the current dashboard password in a header. With Claude Code:');
  } else if (loginDisabled) {
    $('#mcp-help').textContent =
      t('The login is turned off (ADMIN_AUTH_DISABLED), so clients need no password. With Claude Code:');
  }
  const access =
    passwordLogin || loginDisabled
      ? []
      : ['"CF-Access-Client-Id: <client-id>"', '"CF-Access-Client-Secret: <client-secret>"'];
  const headers = passwordLogin ? ['"Authorization: Bearer <ADMIN_PASSWORD>"'] : access;
  $('#mcp-command').textContent = [
    `claude mcp add --transport http mypay ${url}`,
    ...headers.map((header) => `  --header ${header}`),
  ].join(' \\\n');

  const curl = (path, token, body, answer) =>
    [
      `curl -X POST ${location.origin}${path} \\`,
      ...access.map((header) => `  -H ${header} \\`),
      `  -H "Authorization: Bearer <${token}>" \\`,
      '  -H "Content-Type: application/json" \\',
      `  -d '${JSON.stringify(body)}'`,
      '',
      ...answer,
    ].join('\n');
  $('#api-command').textContent = curl(
    '/api/payment-requests',
    'GATEWAY_API_TOKEN',
    { amount: 50000, gatewayName: '<bank name>' },
    [
      '# 201 {"id":"...","qrUrl":"https://img.vietqr.io/...","description":"...","status":"pending",...}',
    ],
  );
  $('#paid-command').textContent = curl(
    '/api/public/check',
    'webhook token',
    { content: 'ORD123456', amount: 50000 },
    [
      '# 200 {"paid":true,"payment":{...}}  |  {"paid":false,"payment":null}',
      `# ${t('401 wrong token · 400 invalid data · 503 bank error, try again later')}`,
    ],
  );
}

document.addEventListener('click', (event) => {
  const target = event.target.closest('button, [data-close-modal]');
  if (!target) return;
  const { dataset } = target;
  if (dataset.page) setPage(dataset.page);
  else if (dataset.openPage) setPage(dataset.openPage);
  else if (dataset.action === 'add-bank') openBankModal();
  else if (dataset.simulator === 'off') setSimulator(false);
  else if (dataset.simulator === 'try')
    setSimulator(true).then(() => {
      if (!$('#setting-simulator').checked) return;
      setPage('transactions');
      $('#simulator-form').elements.content.focus();
    });
  else if (dataset.bankEdit) openBankModal(dataset.bankEdit);
  else if (dataset.bankLogin) openLoginModal(dataset.bankLogin);
  else if (dataset.webhookEdit) openWebhookModal(dataset.webhookEdit);
  else if (dataset.webhookTest) whileBusy(target, () => testWebhook(target));
  else if (dataset.webhookDelete) deleteWebhook(dataset.webhookDelete);
  else if (dataset.botAdd) openBotModal(null, dataset.botAdd);
  else if (dataset.botEdit) openBotModal(dataset.botEdit);
  else if (dataset.botTest) whileBusy(target, () => testBot(dataset.botTest));
  else if (dataset.botDelete) deleteBot(dataset.botDelete);
  else if ('closeModal' in dataset) closeModals();
});

document.addEventListener('change', (event) => {
  if (event.target.dataset.bankToggle) whileBusy(event.target, () => toggleBank(event.target));
  if (event.target.dataset.botToggle) whileBusy(event.target, () => toggleBot(event.target));
});

[bankModal, webhookModal, botModal, loginModal].forEach((modal) =>
  modal.addEventListener('click', (event) => {
    if (event.target === modal) dismissModals();
  }),
);
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') dismissModals();
});
document.addEventListener('input', (event) => {
  if (event.target.closest('.modal-backdrop')) typed = true;
});

$('#simulator-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const form = event.target;
  const submit = form.querySelector('button[type="submit"]');
  submit.disabled = true;
  try {
    await api('/simulate', {
      method: 'POST',
      body: JSON.stringify(Object.fromEntries(new FormData(form))),
    });
    form.reset();
    showToast(t('Fake transaction created'));
    await refreshAll();
  } catch (error) {
    showToast(error.message);
  } finally {
    submit.disabled = false;
  }
});
$('#device-copy').addEventListener('click', () => copyText('#device-script'));
$('#prompt-copy').addEventListener('click', () => copyText('#website-prompt'));
$('#start-hide').addEventListener('click', () => {
  prefs.set('start', 'hidden');
  $('#start-card').classList.add('hidden');
});
$('#setting-simulator').addEventListener('change', (event) =>
  setSimulator(event.target.checked),
);
$('#add-webhook-button').addEventListener('click', () => openWebhookModal());
$('#webhook-token-generate').addEventListener('click', generateToken);
$('#refresh-button').addEventListener('click', refreshAll);
$('#bank-type').addEventListener('change', () => updateBankFields(true));
$('#transaction-bank-filter').addEventListener('change', loadTransactions);
$('#transaction-search').addEventListener('input', () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(loadTransactions, 250);
});
$('#search-form').addEventListener('submit', (event) => {
  event.preventDefault();
  $('#transaction-search').value = $('#global-search').value;
  setPage('transactions');
});

// ---------- Helpers ----------
function scalePoints(values, width, height, pad) {
  const max = Math.max(...values, 1);
  const step = values.length > 1 ? width / (values.length - 1) : width;
  return values.map((value, index) => [
    index * step,
    height - pad - (value / max) * (height - pad * 2),
  ]);
}

// Catmull-Rom spline through the points, as cubic Bézier segments.
function smoothPath(points) {
  if (!points.length) return '';
  let path = `M${points[0][0]} ${points[0][1]}`;
  for (let i = 0; i < points.length - 1; i += 1) {
    const [p0, p1, p2, p3] = [
      points[i - 1] || points[i],
      points[i],
      points[i + 1],
      points[i + 2] || points[i + 1],
    ];
    const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
    const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
    path += ` C${c1[0]} ${c1[1]} ${c2[0]} ${c2[1]} ${p2[0]} ${p2[1]}`;
  }
  return path;
}

function statusBadge(status) {
  const labels = {
    ready: t('Ready'),
    connecting: t('Logging in'),
    scanning: t('Checking'),
    error: t('Error'),
    disabled: t('Off'),
    idle: t('Waiting for login'),
  };
  return `<span class="status ${escapeHtml(status.state)}">${escapeHtml(
    labels[status.state] || status.state,
  )}</span>`;
}

function bankName(type) {
  return bankNames[type]?.[0] || type;
}

function bankShortName(type) {
  return bankNames[type]?.[1] || '?';
}

function groupDigits(value) {
  return String(value || '')
    .replace(/(.{4})/g, '$1 ')
    .trim();
}

function formatMoney(value) {
  return `${new Intl.NumberFormat(numberLocale).format(Number(value) || 0)} ₫`;
}

function formatDate(value) {
  return new Intl.DateTimeFormat(dateLocale, {
    dateStyle: 'short',
    timeStyle: 'short',
    timeZone: 'Asia/Ho_Chi_Minh',
  }).format(new Date(value));
}

function escapeHtml(value) {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#039;');
}

let toastTimer;
function showToast(message, duration = 2600) {
  const toast = $('#toast');
  toast.textContent = message;
  toast.classList.remove('hidden');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toast.classList.add('hidden'), duration);
}

// After logging out, "Back" must not bring this page back from memory.
window.addEventListener('pageshow', (event) => {
  if (event.persisted) location.reload();
});
let events;
let liveTimer;
function liveUpdates() {
  events?.close();
  if (isDemo || !window.EventSource || !Number(prefs.get('refresh')) || document.hidden) return;
  events = new EventSource(apiBase + '/events');
  events.onmessage = () => {
    if (liveTimer) return;
    liveTimer = setTimeout(() => {
      liveTimer = null;
      if (document.hidden || modalIsOpen()) return;
      if (currentPage() === 'orders') loadOrders();
      else if (currentPage() === 'transactions') loadTransactions();
      else if (currentPage() === 'overview') refreshAll();
    },300);
  };
}
document.addEventListener('visibilitychange', liveUpdates);
loadIdentity().then(() => { refreshAll(); scheduleRefresh(); });
if (location.hash === '#settings') {
  history.replaceState(null, '', location.pathname);
  setPage('settings');
}

// Storefront management
$('#orders-site').onchange = resetOrders;
function closeSiteResult() {
  $('#site-result textarea').value = '';
  $('#site-result').classList.add('hidden');
}
$('#site-result button').onclick = closeSiteResult;
let directory = [], customerTargets = [], customerPage = 0, customerRequest = 0;
const reloadCustomers = () => loadSites(true).catch(e => showToast(e.message));
$('#customer-add').onclick = () => {
  closeSiteResult();
  const hidden = $('#sites-panel').classList.toggle('hidden');
  $('#customer-add').textContent = hidden ? t('Add website') : t('Close');
  if (!hidden) $('#site-create input').focus();
};
$('#customer-refresh').onclick = reloadCustomers;
$('#customer-search').oninput = $('#customer-filter').onchange = $('#customer-sort').onchange = () => {
  customerPage = 0;
  closeSiteResult();
  renderCustomers();
};
$('#customer-prev').onclick = () => { customerPage--; renderCustomers(); };
$('#customer-next').onclick = () => { customerPage++; renderCustomers(); };
function siteResult(title, text) {
  $('#site-message').textContent = title;
  $('#site-result textarea').value = text;
  $('#site-result').classList.remove('hidden');
  $('#site-result textarea').select();
  $('#site-result').scrollIntoView({block:'nearest'});
}
async function loadSites(detailed = currentPage() === 'customers') {
  const seq = ++customerRequest;
  const {sites, targets, templates} = await api(detailed ? '/customers' : '/sites');
  if (seq !== customerRequest) return;
  const filter = $('#orders-site');
  const selected = filter.value;
  filter.replaceChildren(new Option(t('All websites'),''),
    ...sites.map(s => new Option(s.title+' · '+s.owner, s.id)));
  filter.value = selected;
  filter.classList.toggle('hidden', !sites.length);
  const h = escapeHtml;
  setHtml($('#site-targets'), targets.map(g =>
    `<label><input type="checkbox" name="gateways" value="${h(g.gatewayName)}">${h(g.gatewayName)} · ${h(g.accountNo)}</label>`
  ).join('') || t('Add a receiving account first'));
  if (!detailed) return;
  directory = sites;
  renderTemplates(templates);
  customerTargets = targets;
  renderCustomers();
}

function storeFlags(s) {
  const {daysLeft,monthlyLimit,used} = s.stats;
  const expired = daysLeft !== null && daysLeft < 0;
  const soon = daysLeft !== null && daysLeft >= 0 && daysLeft <= 7;
  const full = monthlyLimit !== null && used >= monthlyLimit;
  return {off:!s.enabled, expired, soon, full, active:s.enabled && !expired && !full};
}

function renderCustomers() {
  const h = escapeHtml;
  const targets = customerTargets;
  const normalize = value => value.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g,'').replaceAll('đ','d');
  const search = normalize($('#customer-search').value.trim());
  const state = $('#customer-filter').value;
  const sort = $('#customer-sort').value;
  const matches = directory.filter(s =>
    (!state || storeFlags(s)[state]) &&
    normalize([s.title,s.owner,s.id,s.stats.plan].join(' ')).includes(search));
  matches.sort((a,b) => (sort === 'end' ? (a.stats.daysLeft ?? Infinity)-(b.stats.daysLeft ?? Infinity) :
    sort === 'sales' ? b.stats.revenue-a.stats.revenue : 0) || a.title.localeCompare(b.title,numberLocale));
  const metrics = [[t('All websites'),directory.length],[t('Active'),directory.filter(s=>storeFlags(s).active).length],
    [t('Expires within 7 days'),directory.filter(s=>storeFlags(s).soon).length],
    [t('Revenue excluding tests'),formatMoney(directory.reduce((total,s)=>total+s.stats.revenue,0))]];
  setHtml($('#customer-metrics'),metrics.map(([label,value]) =>
    `<div class="card"><small>${label}</small><strong>${h(value)}</strong></div>`).join(''));
  const size = 15;
  customerPage = Math.max(0,Math.min(customerPage,Math.ceil(matches.length/size)-1));
  const first = customerPage*size;
  $('#customer-count').textContent = matches.length ?
    (first+1)+'–'+Math.min(first+size,matches.length)+' / '+matches.length : t('No websites found');
  $('#customer-prev').disabled = !customerPage;
  $('#customer-next').disabled = first+size >= matches.length;
  const open = new Set([...document.querySelectorAll('#site-list details[open]')].map(el=>el.closest('article').dataset.shop));
  setHtml($('#site-list'), matches.slice(first,first+size).map(s => {
    const f = storeFlags(s);
    const info = s.stats;
    const badge = f.off ? t('Disabled') : f.expired ? t('Expired') : f.full ? t('Monthly limit reached') :
      f.soon ? t('Expires within 7 days') : t('Active');
    return `<article class="card" data-shop="${s.id}">
    <details ${open.has(s.id)?'open':''}>
      <summary>
        <span class="customer-name"><strong>${h(s.title)}</strong><small>${h(s.owner)}</small></span>
        <span><b>${h(info.plan || t('Standard'))}</b><small>${h(info.validUntil || t('No expiry'))}</small></span>
        <span><b>${info.used} / ${info.monthlyLimit ?? '∞'}</b><small>${t('Orders this month')}</small></span>
        <span><b>${formatMoney(info.revenue)}</b><small>${t('Paid')} ${info.paid} / ${info.orders}</small></span>
        <span class="customer-badge ${!f.active?'blocked':f.soon?'soon':''}">${badge}</span>
      </summary>
      <div class="customer-meta">
        <small>ID · ${s.id}</small>
        <small>${t('Store login')} · ${info.login?t('Enabled'):t('Disabled')}</small>
        <small>2FA · ${info.twoFactor?t('Enabled'):t('Disabled')}</small>
        <small>${t('Last login')} · ${info.lastLogin?formatDate(info.lastLogin):'—'}</small>
      </div>
      <div class="muted">${h(s.gateways.join(', '))} · ${s.limit} ${t('requests/min')} · ${h(s.webhook)}</div>
      <div class="review-toolbar">
        <button class="btn small primary" data-shop-action="orders">${t('Orders')}</button>
        <button class="btn small" data-shop-action="profile">${t('Edit profile')}</button>
        <button class="btn small" data-shop-action="renewals">${t('Renewal history')}</button>
        <button class="btn small" data-shop-action="summary">${t('Revenue and activity')}</button>
        ${s.enabled ? '<button class="btn small" data-shop-action="owner-login">'+t('Issue store login')+'</button>' : ''}
        <button class="btn small" data-shop-action="plan">${t('Service plan')}</button>
        <button class="btn small" data-shop-action="owner-reset-2fa">${t('Reset 2FA')}</button>
        <button class="btn small" data-shop-action="owner-revoke">${t('Revoke store login')}</button>
        <button class="btn small" data-shop-action="rotate">${t('Rotate keys')}</button>
        <button class="btn small" data-shop-action="${s.enabled?'disable':'enable'}">${s.enabled?t('Disable website'):t('Enable website')}</button>
      </div>
      <div class="customer-log hidden" data-history></div>
      <form class="site-fields hidden" data-profile>
        <label>${t('Website name')}<input name="title" maxlength="80" value="${h(s.title)}" required></label>
        <label>${t('Shop owner')}<input name="owner" maxlength="120" value="${h(s.owner)}" required></label>
        <label>${t('Requests per minute')}<input type="number" name="limit" value="${s.limit}" min="1" max="600" required></label>
        <button class="btn primary">${t('Save profile')}</button>
      </form>
      <form class="site-fields hidden" data-plan>
        <label>${t('Pricing templates')}<select data-apply-template>${templateOptions()}</select></label>
        <label>${t('Plan name')}<input name="planName" maxlength="60" required></label>
        <label>${t('Orders per month')}<input name="monthlyLimit" type="number" min="1" max="4294967295" placeholder="${t('Unlimited')}"></label>
        <label>${t('Valid through')}<input name="validUntil" type="date" min="2000-01-01" max="2999-12-31"></label>
        <label>${t('Renewal account')}<select name="renewalGateway">
          <option value="">${t('No QR renewal')}</option>
          ${targets.map(g => '<option value="'+h(g.gatewayName)+'">'+h(g.gatewayName)+' · '+h(g.accountNo)+(g.type==='TEST'?' · TEST':'')+'</option>').join('')}
        </select></label>
        <label>${t('Renewal fee (VND)')}<input name="renewalPrice" type="number" min="2000" max="9999999999999"></label>
        <label>${t('Days per renewal')}<input name="renewalDays" type="number" min="1" max="366"></label>
        <span class="muted" data-usage></span>
        <button class="btn primary">${t('Save plan')}</button>
      </form>
      ${s.enabled ? `<form class="review-toolbar">
        <select name="gatewayName" aria-label="${t('Receiving accounts')}">${s.gateways.map(g => '<option>'+h(g)+'</option>').join('')}</select>
        <input type="number" name="amount" placeholder="${t('Amount (VND)')}" required min="2000" max="9999999999999">
        <button class="btn primary small">${t('Create payment link')}</button>
      </form>` : ''}
    </details></article>`; }).join(''));
}
async function siteAction(button, path, data) {
  button.disabled = true;
  closeSiteResult();
  try {
    const result = await api('/sites'+path, data ? {method:'POST',body:JSON.stringify(data)} : {});
    if (result.password) {
      siteResult(t('Save the store login code now. It appears only once.'), new URL('/merchant',location.origin).href+'\n'+result.password);
      await loadSites(true);
    } else if (path.endsWith('/plan')) {
      const form = button.closest('article').querySelector('[data-plan]');
      form.querySelector('[data-apply-template]').value = '';
      form.elements.planName.value = result.name || t('Standard');
      form.elements.monthlyLimit.value = result.monthlyLimit ?? '';
      form.elements.validUntil.value = result.validUntil || '';
      form.elements.renewalGateway.value = result.renewalGateway || '';
      form.elements.renewalPrice.value = result.renewalPrice ?? '';
      form.elements.renewalDays.value = result.renewalDays ?? '';
      form.querySelector('[data-usage]').textContent = t('Orders this month')+' · '+result.used;
      form.classList.remove('hidden');
      if (data) { showToast(t('Plan saved')); await loadSites(true); }
    } else if (path.endsWith('/owner-revoke') || path.endsWith('/owner-reset-2fa')) {
      showToast(t('Store access revoked'));
      await loadSites(true);
    } else if (result.paymentPath) {
      siteResult(t('Payment link'), new URL(result.paymentPath, location.origin).href);
    } else if (!data) {
      const {orders, paid, revenue, activity} = result;
      siteResult(t('Revenue and activity'), [
        t('Orders')+' '+orders+' · '+t('Paid')+' '+paid,
        t('Revenue excluding tests')+' '+formatMoney(revenue),
        ...activity.map(a => formatDate(a.at)+' · '+a.actor+' · '+a.action),
      ].join('\n'));
    } else {
      if (result.apiKey) {
        siteResult(t('Save these keys now. They appear only once.'), JSON.stringify({
          apiKey:result.apiKey, webhookToken:result.webhookToken, signingKey:result.signingKey,
        }, null, 2));
      }
      if (!path) {
        $('#site-create').reset();
        $('#sites-panel').classList.add('hidden');
        $('#customer-add').textContent = t('Add website');
        $('#customer-filter').value = '';
        $('#customer-search').value = result.id;
      }
      if (path.endsWith('/profile')) showToast(t('Profile saved'));
      await loadSites();
    }
  } catch (e) { showToast(e.message); }
  finally { button.disabled = false; }
}
$('#site-create').onsubmit = async event => {
  event.preventDefault();
  const form = new FormData(event.target);
  const gateways = form.getAll('gateways');
  if (!gateways.length) return showToast(t('Choose a receiving account'));
  const file = form.get('logo');
  if (file.size > 49152) return showToast(t('Choose a PNG or JPEG logo up to 48 KB'));
  const reader = new FileReader();
  const save = logo => siteAction($('#site-create button'), '', {
    ...Object.fromEntries(form), gateways, logo, limit:Number(form.get('limit')),
  });
  if (!file.size) return save('');
  reader.onload = () => save(reader.result);
  reader.onerror = () => showToast(t('Cannot read logo'));
  reader.readAsDataURL(file);
};
$('#site-list').onclick = event => {
  const button = event.target.closest('[data-shop-action]');
  if (!button) return;
  const action = button.dataset.shopAction;
  const path = '/'+button.closest('article').dataset.shop;
  if (action === 'orders') {
    $('#orders-site').value = path.slice(1);
    $('#orders-query').value = '';
    $('#orders-status').value = '';
    $('#orders-period select').value = '';
    $('#orders-period .period-dates').classList.add('hidden');
    orderBefore = [''];
    setPage('orders');
    return;
  }
  if (action === 'profile') {
    button.closest('article').querySelector('[data-profile]').classList.toggle('hidden');
    return;
  }
  if (action === 'renewals') return showRenewals(button,path);
  if (action === 'plan') return siteAction(button, path+'/plan');
  if (action === 'owner-reset-2fa' && !confirm(t('Reset two-factor authentication and revoke the store login code?'))) return;
  if (action === 'summary') return siteAction(button, path);
  if (action === 'owner-login' && !confirm(t('Issue a new login code and end the previous store session?'))) return;
  if (action === 'owner-revoke' && !confirm(t('Revoke the login code and end the store session?'))) return;
  if (action === 'rotate' && !confirm(t('Replace the API key and both webhook secrets immediately?'))) return;
  if (action === 'disable' && !confirm(t('Disable this website and all its payment links?'))) return;
  siteAction(button, path+'/'+action, {});
};
$('#site-list').onsubmit = event => {
  event.preventDefault();
  const form = new FormData(event.target);
  if (event.target.matches('[data-profile]')) {
    return siteAction(event.target.querySelector('button'), '/'+event.target.closest('article').dataset.shop+'/profile',
      {title:form.get('title'),owner:form.get('owner'),limit:Number(form.get('limit'))});
  }
  if (event.target.matches('[data-plan]')) {
    if (!form.get('renewalGateway') && (form.get('renewalPrice') || form.get('renewalDays'))) {
      showToast(t('Select a renewal account or clear the renewal fee and days'));
      return;
    }
    return siteAction(event.target.querySelector('button'), '/'+event.target.closest('article').dataset.shop+'/plan', {
      renewalGateway:form.get('renewalGateway') || null,
      renewalPrice:form.get('renewalGateway') ? Number(form.get('renewalPrice')) : null,
      renewalDays:form.get('renewalGateway') ? Number(form.get('renewalDays')) : null,
      name:form.get('planName'),monthlyLimit:Number(form.get('monthlyLimit')) || null,validUntil:form.get('validUntil') || null,
    });
  }
  siteAction(event.target.querySelector('button'), '/'+event.target.closest('article').dataset.shop+'/links',
    {gatewayName:form.get('gatewayName'),amount:Number(form.get('amount'))});
};

async function showRenewals(button,path) {
  const log = button.closest('article').querySelector('[data-history]');
  if (!log.classList.contains('hidden')) return log.classList.add('hidden');
  const statuses = {renewed:t('Renewed'),expired:t('Expired'),pending:t('Pending'),review:t('Needs review'),test:'TEST'};
  button.disabled = true;
  try {
    const rows = await api('/sites'+path+'/renewals');
    log.replaceChildren();
    for (const row of rows) {
      const line = document.createElement('div');
      line.textContent = [formatDate(row.created),row.code,formatMoney(row.amount),statuses[row.status],
        row.appliedUntil && t('Renewed through {}',row.appliedUntil)].filter(Boolean).join(' · ');
      log.append(line);
    }
    if (!rows.length) log.textContent = t('No renewals yet');
    log.classList.remove('hidden');
  } catch (error) { showToast(error.message); }
  finally { button.disabled = false; }
}

let planTemplates = [];
function templateOptions() {
  return '<option value="">'+t('Custom plan')+'</option>'+planTemplates.map(item =>
    '<option value="'+item.id+'">'+escapeHtml(item.name)+' · '+formatMoney(item.price)+'</option>').join('');
}
function renderTemplates(items) {
  planTemplates = items;
  setHtml($('#template-list'),items.map(item => `<div class="template-row">
    <strong>${escapeHtml(item.name)}</strong>
    <span>${formatMoney(item.price)} / ${t('{} days',item.days)}</span>
    <span class="muted">${t('Orders per month')} · ${item.monthlyLimit ?? '∞'}</span>
    <button class="btn small" data-edit-template="${item.id}">${t('Edit')}</button>
    <button class="btn small" data-remove-template="${item.id}">${t('Remove')}</button>
  </div>`).join(''));
  document.querySelectorAll('[data-apply-template]').forEach(el=>{ el.innerHTML = templateOptions(); });
}
const editor = $('#template-editor');
editor.onreset = () => { editor.elements.id.value = ''; };
editor.onsubmit = async event => {
  event.preventDefault();
  const fields = new FormData(editor);
  const input = {id:Number(fields.get('id')) || null, name:fields.get('title'),
    price:Number(fields.get('price')),days:Number(fields.get('days')),monthlyLimit:Number(fields.get('monthlyLimit')) || null};
  const button = editor.querySelector('button');
  button.disabled = true;
  try {
    renderTemplates(await api('/plan-templates',{method:'POST',body:JSON.stringify(input)}));
    editor.reset();
    showToast(t('Template saved'));
  } catch(e) { showToast(e.message); }
  finally { button.disabled = false; }
};
$('#template-list').onclick = async event => {
  const {editTemplate,removeTemplate} = event.target.dataset;
  const item = planTemplates.find(p=>p.id === Number(editTemplate || removeTemplate));
  if (!item) return;
  if (editTemplate) {
    for (const key of ['id','monthlyLimit','price','days']) editor.elements[key].value = item[key] ?? '';
    editor.elements.title.value = item.name;
    editor.elements.title.focus();
  } else if (confirm(t('Remove this template? Assigned plans stay unchanged.'))) {
    try {
      renderTemplates(await api('/plan-templates/'+item.id,{method:'DELETE'}));
      if (Number(editor.elements.id.value) === item.id) editor.reset();
    } catch(e) { showToast(e.message); }
  }
};
$('#site-list').onchange = event => {
  if (!event.target.matches('[data-apply-template]')) return;
  const template = planTemplates.find(item=>item.id === Number(event.target.value));
  if (!template) return;
  const fields = event.target.form.elements;
  fields.planName.value = template.name;
  fields.monthlyLimit.value = template.monthlyLimit ?? '';
  fields.renewalPrice.value = template.price;
  fields.renewalDays.value = template.days;
  fields.renewalGateway.focus();
  showToast(t('Check the renewal account and expiry date before saving'));
};
