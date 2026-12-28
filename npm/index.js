'use strict';
// Runs the bundled mypay program and talks to it in JSON lines over its
// stdin/stdout (src/embed.rs is the other side).
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const STORE_KEY = 'payments';
const DATE_FIELDS = ['date', 'createdAt', 'updatedAt', 'expiresAt'];

const GateType = Object.freeze(
  Object.fromEntries(
    [
      'MBBANK',
      'ACBBANK',
      'TPBANK',
      'VCBBANK',
      'TECHCOMBANK',
      'VPBANK',
      'VIETINBANK',
      'BIDV',
      'OCB',
      'TIMO',
    ].map((type) => [type, type]),
  ),
);

function findProgram() {
  if (process.env.MYPAY_BINARY) return process.env.MYPAY_BINARY;
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const name = `mypay-${process.platform}-${process.arch}${suffix}`;
  const file = path.join(__dirname, 'bin', name);
  if (!fs.existsSync(file)) {
    throw new Error(
      `The mypay package has no binary for ${process.platform}-${process.arch}. ` +
        'Build it yourself and point MYPAY_BINARY to that file.',
    );
  }
  if (!suffix) {
    try {
      fs.accessSync(file, fs.constants.X_OK);
    } catch {
      fs.chmodSync(file, 0o755); // a package packed on Windows loses this bit
    }
  }
  return file;
}

function reviveDates(value) {
  if (!value || typeof value !== 'object') return value;
  for (const field of DATE_FIELDS) {
    if (typeof value[field] === 'string') value[field] = new Date(value[field]);
  }
  if (value.payment) reviveDates(value.payment);
  return value;
}

async function createMypay(options) {
  const { onPayment, solveCaptcha, store } = options;
  const saved = (await store?.get(STORE_KEY)) || undefined;
  const child = spawn(findProgram(), ['embed'], {
    stdio: ['pipe', 'pipe', 'inherit'],
    windowsHide: true,
  });
  const calls = new Map();
  let nextId = 0;
  let stopped = false;
  let gone = false;
  let onReady;
  const ready = new Promise((resolve, reject) => {
    onReady = { resolve, reject };
  });
  const send = (message) => child.stdin.write(JSON.stringify(message) + '\n');

  // One at a time, in the order the transfers were found.
  let reporting = Promise.resolve();
  let saving = Promise.resolve();
  const failed = new Set();
  const report = (payment) => {
    const id = payment.transaction_id;
    reporting = reporting.then(async () => {
      for (const delay of [0, 250, 1000]) {
        if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
        try {
          await onPayment?.(payment);
          failed.delete(id);
          return;
        } catch (error) {
          console.error(`Mypay: onPayment failed (${id}):`, error);
        }
      }
      failed.add(id);
    });
  };
  const save = (value) => {
    // After reporting: a transfer in the store is not reported again after a crash.
    saving = Promise.all([saving, reporting])
      .then(() => {
        if (!store) return;
        // A later snapshot must not acknowledge a failed callback either.
        if (failed.size) {
          const reported = JSON.parse(value).filter((p) => !failed.has(p.transaction_id));
          value = JSON.stringify(reported);
        }
        return store.set(STORE_KEY, value);
      })
      .catch((error) =>
        console.error('Mypay: could not save payments to the store:', error),
      );
  };
  const answerCaptcha = async (captcha, image) => {
    try {
      send({ captcha, text: String(await solveCaptcha(image)) });
    } catch (error) {
      send({ captcha, error: String(error?.message ?? error) });
    }
  };

  const receive = (message) => {
    if (message.event === 'ready') return onReady.resolve();
    if (message.event === 'fatal') {
      return onReady.reject(new Error(message.message));
    }
    if (message.event === 'payment') return report(reviveDates(message.payment));
    if (message.event === 'save') return save(message.saved);
    if (message.event === 'captcha') {
      return answerCaptcha(message.captcha, message.image);
    }
    const call = calls.get(message.id);
    calls.delete(message.id);
    if (message.error === undefined) call?.resolve(reviveDates(message.result));
    else {
      call?.reject(
        Object.assign(new Error(message.error), { status: message.status }),
      );
    }
  };

  // Not readline: it also splits at U+2028, which a transfer note may contain.
  let buffered = '';
  child.stdout.setEncoding('utf8').on('data', (chunk) => {
    const lines = (buffered + chunk).split('\n');
    buffered = lines.pop();
    for (const line of lines) {
      if (!line.startsWith('{')) continue;
      let message;
      try {
        message = JSON.parse(line);
      } catch {
        // An error thrown here would end the whole app.
        console.error('Mypay: ignored a line of output that is not JSON');
        continue;
      }
      receive(message);
    }
  });
  child.stdin.on('error', () => {}); // 'exit' reports it
  const exited = new Promise((resolve) => {
    const end = (reason) => {
      if (gone) return;
      gone = true;
      child.stdout.destroy();
      const error = new Error(stopped ? 'Mypay has stopped' : reason);
      onReady.reject(error);
      for (const call of calls.values()) call.reject(error);
      calls.clear();
      if (!stopped) console.error(`Mypay: ${reason}`);
      resolve();
    };
    child.on('error', (error) => end(`could not start: ${error.message}`));
    const closed = (code) => end(`the mypay process exited (code ${code})`);
    child.on('close', closed);
    // A browser that outlives a crash may hold the output open, and 'close' never comes.
    child.on('exit', (code) => setTimeout(closed, 1000, code).unref());
  });

  const stop = async () => {
    stopped = true;
    child.stdin.end();
    const timer = setTimeout(() => child.kill(), 5000);
    await exited;
    clearTimeout(timer);
    // Limited, because onPayment itself may be waiting for stop().
    let limit;
    await Promise.race([
      Promise.all([reporting, saving]),
      new Promise((resolve) => (limit = setTimeout(resolve, 10000))),
    ]);
    clearTimeout(limit);
  };

  send({
    gateways: options.gateways,
    proxies: options.proxies ?? [],
    autoScan: Boolean(options.autoScan),
    simulator: Boolean(options.simulator),
    hasCaptchaSolver: Boolean(solveCaptcha),
    saved,
  });
  try {
    await ready;
  } catch (error) {
    await stop();
    throw error;
  }

  const call = (method, params = {}) =>
    new Promise((resolve, reject) => {
      if (gone || stopped) return reject(new Error('Mypay has stopped'));
      const id = nextId++;
      calls.set(id, { resolve, reject });
      send({ id, method, params });
    });

  return {
    getTargets: () => call('getTargets'),
    createPaymentRequest: ({ amount, gatewayName }) =>
      call('createPaymentRequest', { amount, gatewayName }),
    getPaymentRequest: (id) => call('getPaymentRequest', { id }),
    verifyPaymentRequest: (id) => call('verifyPaymentRequest', { id }),
    getStatus: (gatewayName) => call('getStatus', { gatewayName }),
    startLogin: (gatewayName) => call('startLogin', { gatewayName }),
    getLoginState: (gatewayName) => call('getLoginState', { gatewayName }),
    answerLogin: (gatewayName, id, value) =>
      call('answerLogin', { gatewayName, id, value }),
    simulatePayment: ({ amount, content }) =>
      call('simulatePayment', { amount, content }),
    stop,
  };
}

module.exports = { createMypay, GateType };
