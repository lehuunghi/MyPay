'use strict';
translatePage();
const el = id => document.getElementById(id);
const number = value => new Intl.NumberFormat(numberLocale).format(value);
const money = value => number(value) + ' ₫';
const labels = {
  success: t('Paid'), pending: t('Pending'), expired: t('Expired'),
  failed: t('Check failed'), checking: t('Checking'),
};
let factorActive = false, planBlocked = false;
let renewalRevision = '', invoice = '', timer, overviewVersion = 0;
let sessionEpoch = 0;
let store = '', cursors = [''], next = '', filters = '', revision = 0;

function signedOut() {
  sessionEpoch++;
  overviewVersion++;
  clearBill('');
  renewalRevision = '';
  el('expiry').textContent = '';
  el('renew').hidden = true;
  el('period').value = 'day';
  store = '';
  revision++;
  el('dashboard').hidden = true;
  el('login').hidden = false;
  el('login').reset();
  el('security').open = false;
  el('renewal-history').open = false;
  el('renewal-list').replaceChildren();
  el('period-total').textContent = '';
  el('usage').hidden = true;
  setFactor(false);
  el('plan').textContent = '';
  el('filters').reset();
  el('create').reset();
  el('link').hidden = true;
  el('link').value = '';
  el('logo').removeAttribute('src');
  for (const id of ['title','chart','total','orders','paid','rows','target']) el(id).replaceChildren();
  filters = '';
  cursors = [''];
  next = '';
}

async function api(path, data) {
  const epoch = sessionEpoch;
  const headers = {'Content-Type':'application/json'};
  if (store) headers['X-Mypay-Store'] = store;
  const response = await request('/api/merchant/'+path, {
    headers, method:data ? 'POST':'GET', body:data ? JSON.stringify(data):undefined,
    credentials:'same-origin', cache:'no-store',
  });
  if (epoch !== sessionEpoch) return null;
  if (!response.ok) {
    const error = await response.json().catch(() => ({}));
    if (response.status === 401 && path !== 'login') {
      const initial = !store;
      signedOut();
      if (initial) return null;
    }
    throw Error(translateMessage(error.message) || t('Request failed'));
  }
  const result = await (path.includes('.xlsx') ? response.blob() : response.json());
  return epoch === sessionEpoch ? result : null;
}
function run(task) {
  return async event => {
    event?.preventDefault();
    const button = event?.submitter || event?.currentTarget;
    if (button) button.disabled = true;
    el('notice').textContent = '';
    try { await task(); }
    catch (e) { el('notice').textContent = e.message; }
    finally {
      if (button) button.disabled = button.id === 'prev' ? cursors.length === 1 :
        button.id === 'next' ? !next : button.form?.id === 'create' && (planBlocked || !el('target').value);
    }
  };
}

async function loadOrders(stack, query) {
  const current = ++revision;
  const params = new URLSearchParams(query);
  params.set('before',stack.at(-1));
  const rows = await api('orders?'+params);
  if (!rows || current !== revision) return;
  cursors = stack;
  filters = query;
  next = rows.length > 50 ? rows[49].cursor : '';
  el('prev').disabled = stack.length === 1;
  el('next').disabled = !next;
  const body = el('rows');
  body.replaceChildren();
  const format = new Intl.DateTimeFormat(dateLocale,{timeZone:'Asia/Ho_Chi_Minh',dateStyle:'short',timeStyle:'short'});
  for (const row of rows.slice(0,50)) {
    const tr = body.insertRow();
    const status = row.review ? t('Needs review') : labels[row.status] || row.status;
    for (const value of [format.format(new Date(row.created)),row.code,money(row.amount),
      row.received == null ? '—' : money(row.received),status + (row.simulated ? ' · TEST':'')]) {
      tr.insertCell().textContent = value;
    }
  }
  if (!rows.length) {
    const td = body.insertRow().insertCell();
    td.colSpan = 5;
    td.textContent = t('No matching orders');
  }
}
let historyVersion = 0;
async function loadRenewals() {
  const version = ++historyVersion;
  const list = el('renewal-list');
  list.replaceChildren();
  const rows = await api('renewals');
  if (!rows || version !== historyVersion || !store) return;
  const status = {renewed:t('Renewed'),expired:t('Expired'),pending:t('Pending'),review:t('Needs review'),test:'TEST'};
  const fmt = new Intl.DateTimeFormat(dateLocale,{timeZone:'Asia/Ho_Chi_Minh',dateStyle:'short',timeStyle:'short'});
  for (const row of rows) {
    const line = list.insertRow();
    for (const value of [fmt.format(new Date(row.created)),row.code,money(row.amount),status[row.status],row.appliedUntil || '—']) {
      line.insertCell().textContent = value;
    }
  }
  if (!rows.length) {
    const td = list.insertRow().insertCell();
    td.colSpan = 5;
    td.textContent = t('No renewals yet');
  }
}
el('renewal-history').ontoggle = () => {
  if (el('renewal-history').open) run(loadRenewals)();
};
async function refresh(reset = false) {
  const version = ++overviewVersion;
  const data = await api('overview?group='+el('period').value);
  if (!data || version !== overviewVersion) return;
  store = data.id;
  el('title').textContent = data.title;
  el('logo').hidden = !data.logo;
  if (data.logo) el('logo').src = data.logo;
  el('total').textContent = money(data.totals.revenue);
  el('orders').textContent = number(data.totals.orders);
  el('paid').textContent = number(data.totals.paid);
  el('period-total').textContent = money(data.days.reduce((sum,day) => sum+day.amount,0));
  const peak = Math.max(1,...data.days.map(day => day.amount));
  el('chart').style.setProperty('--columns',data.days.length);
  el('chart').replaceChildren(...data.days.map(({day,amount}) => {
    const column = document.createElement('div');
    const bar = document.createElement('span');
    bar.style.height = Math.round(amount/peak*110)+'px';
    const label = document.createElement('strong');
    label.textContent = number(amount);
    column.append(label,bar,(day.length === 10 ? day.slice(5) : day).split('-').reverse().join('/'));
    return column;
  }));
  const target = el('target');
  const old = target.value;
  target.replaceChildren(...data.targets.map(g =>
    new Option(g.name+' · '+g.bank+' '+g.account+(g.test?' · TEST':''),g.name)));
  if (data.targets.some(g => g.name === old)) target.value = old;
  const plan = data.plan;
  planBlocked = plan.expired || plan.full;
  el('usage').hidden = !plan.monthlyLimit;
  if (plan.monthlyLimit) {
    el('usage').max = plan.monthlyLimit;
    el('usage').value = plan.used;
  }
  if (el('renewal-history').open) run(loadRenewals)();
  el('expiry').textContent = plan.daysLeft === 0 ? t('Your plan expires today') :
    plan.daysLeft > 0 && plan.daysLeft <= 7 ? t('Your plan expires in {} days',plan.daysLeft) : '';
  renewalRevision = plan.revision || '';
  el('renew').hidden = !renewalRevision || !!invoice;
  if (renewalRevision) el('renew').textContent = t('Renew by QR')+' · '+money(plan.renewalPrice)+' · '+t('{} days',plan.renewalDays);
  el('plan').textContent = [
    plan.name || t('Standard'),
    t('Orders this month')+' '+plan.used+' / '+(plan.monthlyLimit ?? t('Unlimited')),
    plan.validUntil && t('Valid through')+' '+plan.validUntil,
    plan.expired ? t('Store plan expired') : plan.full && t('Monthly order limit reached'),
  ].filter(Boolean).join(' · ');
  if (factorActive !== data.twoFactor || el('pair').hidden) setFactor(data.twoFactor);
  el('create').querySelector('button').disabled = planBlocked || !data.targets.length;
  if (!data.targets.length) target.add(new Option(t('No receiving account available'),''));
  el('login').hidden = true;
  el('dashboard').hidden = false;
  if (reset) el('filters').reset();
  await loadOrders(reset ? [''] : cursors,reset ? '' : filters);
}

function setFactor(active) {
  factorActive = active;
  el('factorForm').reset();
  el('pair').hidden = true;
  el('setupSecret').textContent = '';
  el('authQR').removeAttribute('src');
  el('authPassword').hidden = false;
  el('authPassword').required = true;
  el('authCode').hidden = !active;
  el('authCode').required = active;
  el('factorButton').textContent = active ? t('Disable 2FA') : t('Set up 2FA');
  el('factorTitle').textContent = t('Two-factor authentication')+' · '+(active ? t('Enabled') : t('Disabled'));
}
el('security').ontoggle = () => {
  if (!el('security').open) setFactor(factorActive);
};
el('factorForm').onsubmit = run(async () => {
  const action = factorActive ? 'disable' : el('pair').hidden ? 'setup' : 'confirm';
  const password = el('authPassword').value.trim();
  const code = el('authCode').value;
  el('authPassword').value = '';
  el('authCode').value = '';
  const data = await api('2fa/'+action,{password,code});
  if (!store || !data || !el('security').open) return;
  if (action === 'setup') {
    el('authPassword').required = false;
    el('authPassword').hidden = true;
    el('authCode').required = true;
    el('authCode').hidden = false;
    el('pair').hidden = false;
    el('authQR').src = data.qr;
    el('setupSecret').textContent = data.secret;
    el('factorButton').textContent = t('Confirm 2FA');
    el('authCode').focus();
  } else {
    setFactor(data.twoFactor);
    el('security').open = false;
  }
});
el('login').onsubmit = run(async () => {
  const password = el('password').value.trim();
  el('password').value = '';
  const code = el('otp').value.trim();
  el('otp').value = '';
  await api('login',{password,code});
  await refresh(true);
});
el('logout').onclick = run(async () => {
  await api('logout',{});
  signedOut();
});
el('refresh').onclick = run(() => refresh());
el('period').onchange = run(() => refresh());
function clearBill(message) {
  clearTimeout(timer);
  invoice = '';
  el('bill').hidden = true;
  el('billQR').removeAttribute('src');
  for (const id of ['billAmount','billCode','billBank','billExpires']) el(id).textContent = '';
  el('billStatus').textContent = message;
  el('renew').hidden = !renewalRevision;
}
async function pollBill(order) {
  if (invoice !== order.id) return;
  try {
    const status = await api('renew/'+order.id);
    if (!status || invoice !== order.id) return;
    if (status.status === 'success') {
      clearBill(status.appliedUntil ? t('Renewed through {}',status.appliedUntil) : t('Test payment received. Your plan has not changed.'));
      await refresh();
      return;
    }
    if (!status.available) {
      clearBill(t('Receiving account changed'));
      return;
    }
    if (status.review || status.status === 'expired') {
      clearBill(status.review ? t('Payment needs review. Do not transfer again.') : t('Renewal QR expired'));
      return;
    }
    el('bill').hidden = Date.now() >= Date.parse(order.expiresAt);
    el('billStatus').textContent = order.test ? t('Test QR only. No extension will be applied.') : t('Waiting for renewal payment');
  } catch (error) {
    if (invoice !== order.id) return;
    el('bill').hidden = true;
    el('billStatus').textContent = error.message;
  }
  timer = setTimeout(() => pollBill(order),5000);
}
el('renew').onclick = run(async () => {
  const order = await api('renew',{revision:renewalRevision});
  if (!store || !order) return;
  invoice = order.id;
  el('renew').hidden = true;
  el('billAmount').textContent = money(order.amount);
  el('billBank').textContent = [order.bank,order.account,order.name].join(' · ');
  el('billCode').textContent = order.code;
  el('billExpires').textContent = t('Expires at {}',new Date(order.expiresAt).toLocaleTimeString(dateLocale));
  el('billQR').src = order.qr;
  await pollBill(order);
});
el('create').onsubmit = run(async () => {
  el('link').hidden = true;
  const order = await api('links',{amount:Number(el('amount').value),gatewayName:el('target').value});
  if (!store || !order) return;
  el('link').value = new URL(order.paymentPath,location.origin).href;
  el('link').hidden = false;
  el('link').select();
  await refresh(true);
});
el('link').onclick = () => el('link').select();
const query = () => new URLSearchParams(new FormData(el('filters'))).toString();
el('filters').onsubmit = run(() => loadOrders([''],query()));
el('prev').onclick = run(() => loadOrders(cursors.slice(0,-1),filters));
el('next').onclick = run(() => loadOrders([...cursors,next],filters));
el('export').onclick = run(async () => {
  const file = await api('orders.xlsx?'+query());
  if (!file || !store) return;
  const a = document.createElement('a');
  a.href = URL.createObjectURL(file);
  a.download = 'mypay-orders.xlsx';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href),10000);
});
async function checkSession() {
  if (!store || document.hidden) return;
  try { await api('session'); }
  catch (error) { el('notice').textContent = error.message; }
}
setInterval(checkSession,30000);
document.addEventListener('visibilitychange', checkSession);
window.addEventListener('pageshow',event => {
  if (event.persisted) location.reload();
});
run(() => refresh())();
