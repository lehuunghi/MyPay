translatePage();
const $ = (selector) => document.querySelector(selector);
const STATES = {
  waiting: [t('Waiting'), 'connecting'],
  failed: [t('Failed'), 'error'],
  done: [t('Sent'), 'ready'],
};
const formatDate = new Intl.DateTimeFormat(dateLocale, {
  dateStyle: 'short',
  timeStyle: 'medium',
  timeZone: 'Asia/Ho_Chi_Minh',
});
const formatMoney = new Intl.NumberFormat(numberLocale);
let lastLoad = 0;

async function api(path, options) {
  const response = await request(`/api/admin/jobs${path}`, options);
  if (response.status === 401) location.assign('/');
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(translateMessage(data.message) || `HTTP ${response.status}`);
  }
  return data;
}

async function run(action) {
  const error = $('#error');
  error.classList.add('hidden');
  try {
    await action();
  } catch (reason) {
    error.textContent = reason.message;
    error.classList.remove('hidden');
  }
}

async function load() {
  const load = ++lastLoad;
  const jobs = await api(`?state=${$('#state').value}`);
  if (load !== lastLoad) return;
  $('#empty').classList.toggle('hidden', jobs.length > 0);
  $('#jobs').replaceChildren(...jobs.map(row));
}

function row(job) {
  const line = document.createElement('tr');
  // Contents and errors come from outside: always text, never HTML.
  const cell = (text, className = '') => {
    const element = line.insertCell();
    element.textContent = text;
    element.className = className;
    return element;
  };
  cell(formatDate.format(new Date(job.updatedAt)));
  cell(`${job.kind === 'bot' ? t('Notification') : 'Webhook'} ${job.target}`);
  cell(job.payment.content, 'content');
  cell(`+${formatMoney.format(job.payment.amount)} ₫`, 'right');
  const [label, style] = STATES[job.state];
  const status = document.createElement('span');
  status.className = `status ${style}`;
  status.textContent = label;
  cell('').append(status);
  cell(translateMessage(job.error) || '', 'content');

  const actions = cell('');
  const replay = job.kind === 'webhook' && job.state === 'done';
  if (replay || (job.state !== 'done' && job.error)) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'btn ghost small';
    button.textContent = t('Send again');
    button.addEventListener('click', () => {
      if (replay && !confirm(t('Send this payment to the current webhook again? Check that your shop ignores duplicate transaction IDs.'))) return;
      button.disabled = true;
      run(async () => {
        await api(`/${job.kind}/${encodeURIComponent(job.id)}/${replay ? 'replay' : 'retry'}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: replay ? JSON.stringify({ updated: Date.parse(job.updatedAt) }) : undefined,
        });
        await load();
      }).finally(() => (button.disabled = false));
    });
    actions.append(button);
  }
  return line;
}

$('#state').addEventListener('change', () => run(load));
$('#refresh').addEventListener('click', () => run(load));
run(load);
