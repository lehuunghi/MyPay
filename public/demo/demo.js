// Sample data and a simulated /api/admin/* API for the /demo page.
(() => {
  const DEFAULT_VCB_UA =
    'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.7727.56 Safari/537.36';
  const SUPPORTED_BANKS = [
    'ACBBANK',
    'MBBANK',
    'TPBANK',
    'VCBBANK',
    'TECHCOMBANK',
    'VPBANK',
    'VIETINBANK',
    'BIDV',
    'OCB',
    'TIMO',
  ];
  const DEFAULT_BANK_IDS = {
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
  const NAME_PATTERN = /^[a-zA-Z0-9_-]{3,50}$/;
  const bad = (text, status = 400) => Demo.fail(status, text);

  const maskValue = (value) => {
    if (!value) return '';
    if (value.length <= 7) return '***';
    return `${value.slice(0, 2)}***${value.slice(-2)}`;
  };

  // Days are those of Vietnam, as in the app.
  const DAY = 864e5;
  const dayOf = (date) =>
    new Date(new Date(date).getTime() + 7 * 36e5).toISOString().slice(0, 10);
  const startOf = (day) => new Date(`${day}T00:00:00+07:00`).getTime();

  function dateAt(daysAgo, hour, minute) {
    const now = Date.now();
    const time = startOf(dayOf(now)) - daysAgo * DAY + (hour * 60 + minute) * 60000;
    return new Date(time > now ? now - Math.max(1, minute % 20) * 60000 : time);
  }

  function seed() {
    const nowIso = new Date().toISOString();
    const banks = [
      {
        name: 'vcb_main',
        type: 'VCBBANK',
        enabled: true,
        account: 'DEMO00010001',
        accountName: 'SAMPLE ACCOUNT',
        bankId: '970436',
        maskedLoginId: 'de***01',
        deviceIdConfigured: true,
        userAgent: DEFAULT_VCB_UA,
        passwordConfigured: true,
        status: { state: 'ready', updatedAt: nowIso },
      },
      {
        name: 'mb_shop',
        type: 'MBBANK',
        enabled: true,
        account: 'DEMO00020002',
        accountName: 'SAMPLE ACCOUNT',
        bankId: '970422',
        maskedLoginId: 'de***02',
        deviceIdConfigured: false,
        userAgent: '',
        passwordConfigured: true,
        status: { state: 'ready', updatedAt: nowIso },
      },
      {
        name: 'acb_backup',
        type: 'ACBBANK',
        enabled: true,
        account: 'DEMO00030003',
        accountName: 'SAMPLE ACCOUNT',
        bankId: '970416',
        maskedLoginId: 'de***03',
        deviceIdConfigured: false,
        userAgent: '',
        passwordConfigured: true,
        status: {
          state: 'error',
          message: 'The session has expired, SafeKey verification is needed again.',
          updatedAt: nowIso,
        },
      },
      {
        name: 'tpb_old',
        type: 'TPBANK',
        enabled: false,
        account: 'DEMO00040004',
        accountName: 'SAMPLE ACCOUNT',
        bankId: '970423',
        maskedLoginId: 'de***04',
        deviceIdConfigured: true,
        userAgent: '',
        passwordConfigured: true,
        status: { state: 'disabled', updatedAt: nowIso },
      },
    ];

    const webhooks = [
      {
        name: 'shop_main',
        url: 'https://shop.example.com/api/mypay',
        tokenConfigured: true,
        contentRegex: '^MYPAY',
        accountRegex: 'DEMO00010001',
      },
      {
        name: 'membership_bot',
        url: 'https://club.example.com/hooks/payment',
        tokenConfigured: true,
        contentRegex: '^MEMBER',
        accountRegex: '.*',
      },
      {
        name: 'legacy_erp',
        url: 'https://erp.example.com/webhook/bank',
        tokenConfigured: true,
        contentRegex: '^INV',
        accountRegex: 'DEMO00020002',
      },
    ];

    const accountByGate = {
      VCBBANK: 'DEMO00010001',
      MBBANK: 'DEMO00020002',
      ACBBANK: 'DEMO00030003',
      TPBANK: 'DEMO00040004',
    };
    const rows = [
      [0, 9, 14, 'VCBBANK', 350000, 'MYPAY ORD2084 order payment'],
      [0, 8, 42, 'MBBANK', 120000, 'MEMBER T12 MINH ANH'],
      [0, 7, 15, 'VCBBANK', 890000, 'INV-2026-0412 december service fee'],
      [1, 20, 31, 'MBBANK', 245000, 'MYPAY ORD2081 coffee beans combo'],
      [1, 14, 10, 'VCBBANK', 1500000, 'MYPAY ORD2080 pro yearly plan'],
      [2, 16, 48, 'ACBBANK', 420000, 'english textbook payment'],
      [2, 10, 5, 'VCBBANK', 99000, 'MEMBER T12 BAO TRAN'],
      [3, 18, 22, 'MBBANK', 640000, 'INV-2026-0409 hosting renewal'],
      [3, 11, 30, 'VCBBANK', 275000, 'MYPAY ORD2076 cotton t-shirt'],
      [4, 15, 19, 'VCBBANK', 510000, 'MYPAY ORD2072 bluetooth headphones'],
      [4, 9, 44, 'MBBANK', 150000, 'MEMBER T12 GIA HUY'],
      [5, 19, 12, 'VCBBANK', 1280000, 'MYPAY ORD2068 mechanical keyboard'],
      [6, 13, 55, 'ACBBANK', 320000, 'REFUND ORD2059 shipping adjustment'],
      [6, 8, 25, 'MBBANK', 480000, 'INV-2026-0402 weekend workshop ticket'],
      [7, 17, 40, 'VCBBANK', 210000, 'MYPAY ORD2064 dictionary notebook'],
      [8, 12, 18, 'MBBANK', 760000, 'MYPAY ORD2061 wireless mouse'],
      [8, 9, 3, 'VCBBANK', 120000, 'MEMBER T12 KHANH LY'],
      [9, 16, 27, 'VCBBANK', 950000, 'INV-2026-0398 system maintenance'],
      [10, 14, 51, 'TPBANK', 180000, 'MYPAY ORD2054 thermal mug'],
      [11, 11, 9, 'MBBANK', 430000, 'MYPAY ORD2050 LED desk lamp'],
      [11, 19, 36, 'VCBBANK', 1100000, 'MYPAY ORD2049 monitor stand'],
      [12, 15, 14, 'ACBBANK', 260000, 'book club transfer'],
      [13, 10, 22, 'VCBBANK', 590000, 'INV-2026-0391 domain 2 years'],
      [14, 18, 45, 'MBBANK', 310000, 'MYPAY ORD2044 phone case'],
      [15, 13, 7, 'VCBBANK', 840000, 'MYPAY ORD2041 laptop backpack 16'],
      [15, 8, 50, 'MBBANK', 120000, 'MEMBER T12 QUOC BAO'],
      [16, 17, 33, 'VCBBANK', 470000, 'INV-2026-0386 operating fee'],
      [17, 12, 41, 'TPBANK', 290000, 'MYPAY ORD2038 sports water bottle'],
      [18, 16, 5, 'VCBBANK', 1350000, 'MYPAY ORD2035 ergonomic chair deposit'],
      [19, 9, 28, 'MBBANK', 225000, 'MEMBER T12 THANH HA'],
      [20, 14, 16, 'VCBBANK', 680000, 'MYPAY ORD2031 GaN fast charger'],
      [21, 11, 52, 'ACBBANK', 390000, 'INV-2026-0379 document printing'],
      [22, 19, 20, 'MBBANK', 540000, 'MYPAY ORD2026 padded sleeve'],
      [23, 10, 44, 'VCBBANK', 175000, 'MEMBER T12 MINH KHOA'],
      [24, 15, 39, 'VCBBANK', 920000, 'INV-2026-0374 cloud storage plan'],
      [25, 13, 11, 'MBBANK', 360000, 'MYPAY ORD2020 laptop cleaning kit'],
      [26, 17, 58, 'VCBBANK', 710000, 'MYPAY ORD2017 hub USB-C'],
      [27, 9, 17, 'TPBANK', 150000, 'MEMBER T12 NGOC MAI'],
      [28, 14, 29, 'VCBBANK', 1050000, 'INV-2026-0368 technical consulting'],
      [29, 16, 42, 'MBBANK', 460000, 'MYPAY ORD2012 portable mini speaker'],
      [29, 10, 8, 'VCBBANK', 240000, 'MYPAY ORD2011 leather mouse pad'],
      [29, 8, 15, 'VCBBANK', 120000, 'MEMBER T12 DUC ANH'],
    ];

    const transactions = rows
      .map(([daysAgo, hour, minute, gate, amount, content], index) => ({
        transaction_id: `DEMO-${gate.slice(0, 3)}-${String(4200 - index)}`,
        content,
        amount,
        date: dateAt(daysAgo, hour, minute).toISOString(),
        gate,
        account_receiver: accountByGate[gate],
      }))
      .sort((a, b) => new Date(b.date) - new Date(a.date));

    const bot = {
      enabled: true,
      chatId: '',
      chatName: null,
      mail: null,
      language: 'vi',
      payments: true,
      alerts: true,
      minAmount: null,
      reportHour: null,
      contentRegex: '.*',
      accountRegex: '.*',
    };
    const bots = [
      { ...bot, name: 'telegram_1', type: 'TELEGRAM', chatId: '-100200300', chatName: 'Shop team', reportHour: 21 },
      { ...bot, name: 'discord_1', type: 'DISCORD', chatId: '400500600', alerts: false, minAmount: 500000 },
      {
        ...bot,
        name: 'email_1',
        type: 'EMAIL',
        enabled: false,
        mail: { address: 'shop@example.com', host: 'smtp.example.com', port: 465, to: ['owner@example.com'] },
      },
    ];

    return { banks, webhooks, transactions, bots };
  }

  function overview(state) {
    const today = dayOf(Date.now());
    const paymentsToday = state.transactions.filter(
      (payment) => payment.gate !== 'TEST' && dayOf(payment.date) === today,
    );
    return {
      banks: {
        total: state.banks.length,
        enabled: state.banks.filter((b) => b.enabled).length,
        ready: state.banks.filter((b) => b.status.state === 'ready').length,
        errors: state.banks.filter((b) => b.status.state === 'error').length,
      },
      transactions: {
        total: state.transactions.length,
        today: paymentsToday.length,
        todayAmount: paymentsToday.reduce((sum, p) => sum + p.amount, 0),
      },
      recentTransactions: state.transactions.slice(0, 5),
    };
  }

  function validateBankFields(body, isCreate) {
    const type = body.type;
    if (type !== undefined && !SUPPORTED_BANKS.includes(type)) {
      bad('Unsupported bank');
    }
    if (isCreate && !NAME_PATTERN.test((body.name || '').trim())) {
      bad('Gateway name must be 3-50 letters, digits, hyphens or underscores');
    }
    if (isCreate && !String(body.account || '').trim()) {
      bad('A receiving account number is required');
    }
    const needsCredentials = type && type !== 'TECHCOMBANK';
    if (isCreate && needsCredentials && !String(body.loginId || '').trim()) {
      bad('A username is required');
    }
    if (isCreate && needsCredentials && !String(body.password || '').trim()) {
      bad('A bank password is required');
    }
    const needsDevice = type === 'TPBANK' || type === 'VCBBANK';
    const hasDevice = body.deviceFromWindow || String(body.deviceId || '').trim();
    if (isCreate && needsDevice && !hasDevice) {
      bad('A Device ID is required');
    }
  }

  function validateRegex(pattern) {
    try {
      new RegExp(pattern);
    } catch {
      bad(`Invalid regex: ${pattern}`);
    }
  }

  function saveWebhook(state, body, editingName) {
    const name = (editingName || body.name || '').trim();
    if (!NAME_PATTERN.test(name)) {
      bad('Webhook name must be 3-50 letters, digits, hyphens or underscores');
    }
    const existing = state.webhooks.find((w) => w.name === name);
    if (editingName && !existing) bad('Webhook not found', 404);
    if (!editingName && existing) bad('Webhook name already exists');

    const url = (body.url || '').trim();
    if (!/^https?:\/\/[^\s]+$/i.test(url)) {
      bad('The URL must start with http:// or https://');
    }
    const hasToken =
      Boolean(String(body.token || '').trim()) || existing?.tokenConfigured;
    if (!hasToken) bad('A token is required');
    const token = String(body.token || '').trim();
    if (token && token.length < 16) bad('The token needs at least 16 characters');

    const contentRegex = (body.contentRegex || '').trim() || '.*';
    const accountRegex = (body.accountRegex || '').trim() || '.*';
    validateRegex(contentRegex);
    validateRegex(accountRegex);

    const next = {
      name,
      url,
      tokenConfigured: true,
      contentRegex,
      accountRegex,
    };
    if (existing) Object.assign(existing, next);
    else state.webhooks.push(next);
    return next;
  }

  const inRange = (query) => (payment) => {
    const day = dayOf(payment.date);
    return (
      (!query.get('from') || day >= query.get('from')) &&
      (!query.get('to') || day <= query.get('to'))
    );
  };

  function stats(state, query) {
    const [from, to] = [query.get('from'), query.get('to')];
    const step = from === to ? 36e5 : DAY;
    const points = [];
    for (let at = startOf(from); at < startOf(to) + DAY; at += step) {
      const found = state.transactions.filter((payment) => {
        const time = new Date(payment.date).getTime();
        return payment.gate !== 'TEST' && time >= at && time < at + step;
      });
      points.push({
        at: new Date(at).toISOString(),
        count: found.length,
        amount: found.reduce((sum, payment) => sum + payment.amount, 0),
      });
    }
    return points;
  }

  function saveBot(state, body, editingName) {
    const existing = state.bots.find((bot) => bot.name === editingName);
    if (editingName && !existing) bad('Bot not found', 404);
    const type = existing?.type || body.type;
    let name = existing?.name || (body.name || '').trim();
    for (let n = 1; !name; n += 1) {
      const next = `${type.toLowerCase()}_${n}`;
      if (!state.bots.some((bot) => bot.name === next)) name = next;
    }
    const bot = existing || { name, type, chatId: '', chatName: null, mail: null };
    if (!existing && state.bots.some((item) => item.name === name)) {
      bad('This name is already used');
    }
    if (type === 'TELEGRAM' && !(body.chatId || bot.chatId)) {
      bad('Connect a chat first, or enter its chat id');
    }
    for (const key of ['enabled', 'language', 'payments', 'alerts', 'contentRegex', 'accountRegex']) {
      if (body[key] !== undefined) bot[key] = body[key];
    }
    bot.enabled ??= true;
    if (body.chatId) bot.chatId = body.chatId;
    if (body.chatName) bot.chatName = body.chatName;
    if (body.address) {
      const to = (body.to || '').split(',').map((item) => item.trim());
      bot.mail = {
        address: body.address,
        host: body.host || `smtp.${body.address.split('@')[1]}`,
        port: body.port || 465,
        to: to.some(Boolean) ? to.filter(Boolean) : [body.address],
      };
    }
    if (body.minAmount !== undefined) bot.minAmount = body.minAmount || null;
    if (body.reportHour !== undefined) {
      bot.reportHour = body.reportHour < 0 ? null : body.reportHour;
    }
    if (!existing) state.bots.push(bot);
    return bot;
  }
  let linkChecks = 0;

  // These pages need a real login, so the demo does not open them.
  document.addEventListener(
    'click',
    (event) => {
      const link = event.target.closest(
        'a[href="/logout"], a[href="/admin/queues"]',
      );
      if (!link) return;
      event.preventDefault();
      const toast = document.querySelector('#toast');
      if (!toast) return;
      toast.textContent = t('Not available in the demo');
      toast.classList.remove('hidden');
      setTimeout(() => toast.classList.add('hidden'), 2600);
    },
    true,
  );

  const settings = (state) => ({
    version: 'demo',
    scan: state.scan || {
      order_interval_in_sec: 5,
      continuous: true,
      continuous_interval_in_sec: null,
    },
    simulator: Boolean(state.simulator),
  });

  Demo.start({
    name: 'mypay',
    seed,
    where: 'bottom-right',
    lift: 92,
    note: 'It never connects to a bank or sends a webhook.',
    errorBody: (e) => ({ message: e.body?.error || e.message }),
    routes: [
      ['GET', /^\/api\/admin\/me$/, ({ state }) => ({
        user: 'demo@example.com',
        passwordLogin: true,
        loginDisabled: false,
        simulator: Boolean(state.simulator),
        captchaService: false,
      })],
      ['GET', /^\/api\/admin\/settings$/, ({ state }) => settings(state)],
      [
        'PUT',
        /^\/api\/admin\/settings\/simulator$/,
        ({ state, body }) => {
          state.simulator = body.enabled;
          return settings(state);
        },
      ],
      [
        'POST',
        /^\/api\/admin\/simulate$/,
        ({ state, body }) => {
          const amount = Number(body.amount);
          if (!Number.isSafeInteger(amount) || amount < 1) {
            bad('Amount must be a positive whole number (VND)');
          }
          const payment = {
            transaction_id: `DEMO-TEST-${Date.now()}`,
            content: String(body.content || '').trim(),
            amount,
            date: new Date().toISOString(),
            gate: 'TEST',
            account_receiver: 'DEMO00000000',
          };
          state.transactions.unshift(payment);
          return payment;
        },
      ],
      [
        'POST',
        /^\/api\/admin\/device-id$/,
        () => ({ id: 'demo', open: false, found: true, error: null }),
      ],
      ['DELETE', /^\/api\/admin\/device-id$/, () => ({ closed: true })],
      [
        'PUT',
        /^\/api\/admin\/settings\/scan$/,
        ({ state, body }) => {
          state.scan = body;
          return settings(state);
        },
      ],
      ['GET', /^\/api\/admin\/overview$/, ({ state }) => overview(state)],
      ['GET', /^\/api\/admin\/stats$/, ({ state, query }) => stats(state, query)],
      ['GET', /^\/api\/admin\/bots$/, ({ state }) => state.bots],
      ['POST', /^\/api\/admin\/bots$/, ({ state, body }) => saveBot(state, body)],
      [
        'PATCH',
        /^\/api\/admin\/bots\/([^/]+)$/,
        ({ state, params, body }) =>
          saveBot(state, body, decodeURIComponent(params[0])),
      ],
      [
        'DELETE',
        /^\/api\/admin\/bots\/([^/]+)$/,
        ({ state, params }) => {
          const name = decodeURIComponent(params[0]);
          state.bots = state.bots.filter((bot) => bot.name !== name);
          return { deleted: true };
        },
      ],
      [
        'POST',
        /^\/api\/admin\/bots\/([^/]+)\/test$/,
        async () => {
          await Demo.wait(450);
          return { ok: true };
        },
      ],
      [
        'POST',
        /^\/api\/admin\/telegram-link$/,
        () => {
          linkChecks = 0;
          return { username: 'shop_demo_bot', url: '#', groupUrl: '#', code: 'demo1234' };
        },
      ],
      [
        'GET',
        /^\/api\/admin\/telegram-link\/([^/]+)$/,
        () => {
          linkChecks += 1;
          return {
            chat: linkChecks > 2 ? { id: '-100900', name: 'Demo shop', adminId: '1' } : null,
            error: null,
          };
        },
      ],
      ['GET', /^\/api\/admin\/banks$/, ({ state }) => state.banks],
      [
        'POST',
        /^\/api\/admin\/banks$/,
        ({ state, body }) => {
          validateBankFields(body, true);
          const name = body.name.trim();
          if (state.banks.some((b) => b.name === name)) {
            bad('Gateway name already exists', 409);
          }
          const enabled = body.enabled !== false;
          const bank = {
            name,
            type: body.type,
            enabled,
            account: body.account.trim(),
            accountName: (body.accountName || '').trim(),
            bankId: (body.bankId || '').trim() || DEFAULT_BANK_IDS[body.type],
            maskedLoginId: maskValue((body.loginId || '').trim()),
            deviceIdConfigured: Boolean(body.deviceFromWindow || (body.deviceId || '').trim()),
            userAgent:
              (body.userAgent || '').trim() ||
              (body.type === 'VCBBANK' ? DEFAULT_VCB_UA : ''),
            passwordConfigured: Boolean(body.password),
            status: {
              state: enabled ? 'ready' : 'disabled',
              updatedAt: new Date().toISOString(),
            },
          };
          state.banks.push(bank);
          return bank;
        },
      ],
      [
        'PATCH',
        /^\/api\/admin\/banks\/([^/]+)\/toggle$/,
        ({ state, params, body }) => {
          const bank = state.banks.find(
            (b) => b.name === decodeURIComponent(params[0]),
          );
          if (!bank) bad('Gateway not found', 404);
          bank.enabled = body.enabled === true;
          bank.status = {
            state: bank.enabled ? 'ready' : 'disabled',
            updatedAt: new Date().toISOString(),
          };
          return bank;
        },
      ],
      [
        'POST',
        /^\/api\/admin\/banks\/([^/]+)\/login$/,
        () => ({ connected: true, connecting: false }),
      ],
      [
        'PATCH',
        /^\/api\/admin\/banks\/([^/]+)$/,
        ({ state, params, body }) => {
          const bank = state.banks.find(
            (b) => b.name === decodeURIComponent(params[0]),
          );
          if (!bank) bad('Gateway not found', 404);
          validateBankFields({ ...body, type: body.type || bank.type }, false);
          bank.type = body.type || bank.type;
          if (body.enabled !== undefined) bank.enabled = Boolean(body.enabled);
          if ((body.loginId || '').trim()) {
            bank.maskedLoginId = maskValue(body.loginId.trim());
          }
          if (body.password) bank.passwordConfigured = true;
          if ((body.account || '').trim()) bank.account = body.account.trim();
          if (body.accountName !== undefined) {
            bank.accountName = String(body.accountName).trim();
          }
          if ((body.bankId || '').trim()) bank.bankId = body.bankId.trim();
          if ((body.deviceId || '').trim()) bank.deviceIdConfigured = true;
          if ((body.userAgent || '').trim()) {
            bank.userAgent = body.userAgent.trim();
          } else if (bank.type === 'VCBBANK' && !bank.userAgent) {
            bank.userAgent = DEFAULT_VCB_UA;
          }
          bank.status = {
            state: bank.enabled ? 'ready' : 'disabled',
            updatedAt: new Date().toISOString(),
          };
          return bank;
        },
      ],
      ['GET', /^\/api\/admin\/orders$/, () => []],
      ['GET', /^\/api\/admin\/reviews$/, () => []],
      [
        'GET',
        /^\/api\/admin\/transactions$/,
        ({ state, query }) => {
          const search = (query.get('query') || '').trim().toLowerCase();
          const gate = query.get('gate') || '';
          const limit = Math.min(
            Math.max(Number(query.get('limit')) || 200, 1),
            500,
          );
          return state.transactions
            .filter((p) => !gate || p.gate === gate)
            .filter(inRange(query))
            .filter((p) => {
              if (!search) return true;
              return [p.transaction_id, p.content, p.account_receiver].some(
                (v) =>
                  String(v || '')
                    .toLowerCase()
                    .includes(search),
              );
            })
            .slice(0, limit);
        },
      ],
      ['GET', /^\/api\/admin\/webhooks$/, ({ state }) => state.webhooks],
      [
        'POST',
        /^\/api\/admin\/webhooks$/,
        ({ state, body }) => saveWebhook(state, body),
      ],
      [
        'PATCH',
        /^\/api\/admin\/webhooks\/([^/]+)$/,
        ({ state, params, body }) =>
          saveWebhook(state, body, decodeURIComponent(params[0])),
      ],
      [
        'DELETE',
        /^\/api\/admin\/webhooks\/([^/]+)$/,
        ({ state, params }) => {
          const name = decodeURIComponent(params[0]);
          const before = state.webhooks.length;
          state.webhooks = state.webhooks.filter((w) => w.name !== name);
          if (state.webhooks.length === before) {
            bad('Webhook not found', 404);
          }
          return { deleted: true };
        },
      ],
      [
        'POST',
        /^\/api\/admin\/webhooks\/([^/]+)\/test$/,
        async ({ state, params }) => {
          const webhook = state.webhooks.find(
            (w) => w.name === decodeURIComponent(params[0]),
          );
          if (!webhook) bad('Webhook not found', 404);
          await Demo.wait(450);
          if (
            webhook.name === 'legacy_erp' ||
            /fail|error/i.test(webhook.url)
          ) {
            return {
              ok: false,
              status: 502,
              error: 'Bad Gateway',
              ms: 615,
            };
          }
          return { ok: true, status: 200, ms: 128 };
        },
      ],
    ],
  });
})();
