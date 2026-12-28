export declare const GateType: {
  readonly MBBANK: 'MBBANK';
  readonly ACBBANK: 'ACBBANK';
  readonly TPBANK: 'TPBANK';
  readonly VCBBANK: 'VCBBANK';
  readonly TECHCOMBANK: 'TECHCOMBANK';
  readonly VPBANK: 'VPBANK';
  readonly VIETINBANK: 'VIETINBANK';
  readonly BIDV: 'BIDV';
  readonly OCB: 'OCB';
  readonly TIMO: 'TIMO';
};
export type GateType = keyof typeof GateType;

export type Payment = {
  transaction_id: string;
  content: string;
  /** VND */
  amount: number;
  date: Date;
  /** 'TEST' for the simulator. */
  gate: GateType | 'TEST';
  account_receiver: string;
};

export type PaymentTarget = {
  gatewayName: string;
  type: GateType | 'TEST';
  bankId: string;
  bankName: string;
  accountNo: string;
  accountName: string;
};

export type CheckoutRequest = {
  id: string;
  amount: number;
  description: string;
  status: 'pending' | 'checking' | 'success' | 'failed' | 'expired';
  target: PaymentTarget;
  qrUrl: string;
  createdAt: Date;
  updatedAt: Date;
  expiresAt: Date;
  failureReason?: string;
  payment?: Payment;
};

export type GatewayOptions = {
  name: string;
  type: GateType;
  account: string;
  enabled?: boolean;
  login_id?: string;
  password?: string;
  account_name?: string;
  bank_id?: string;
  token?: string;
  proxy?: string;
  device_id?: string;
  user_agent?: string;
  repeat_interval_in_sec?: number;
  get_transaction_day_limit?: number;
  get_transaction_count_limit?: number;
};

export type ProxyOptions = {
  name: string;
  /** http, https, socks4 or socks5 */
  schema: string;
  ip: string;
  port: string;
  username?: string;
  password?: string;
  change_url?: string;
  change_interval_in_sec?: number;
};

export type MypayOptions = {
  gateways: GatewayOptions[];
  /** Retried twice on failure. Deduplicate by transaction_id before delivery. */
  onPayment?: (payment: Payment) => unknown;
  /** Reads a base64 captcha image, so MB Bank and ACB can log in by themselves. Without it, use `startLogin()`. */
  solveCaptcha?: (base64: string) => Promise<string> | string;
  /** Remembers reported transfers across restarts. An ioredis client fits. */
  store?: {
    get(key: string): Promise<string | null | undefined>;
    set(key: string, value: string): Promise<unknown>;
  };
  /** Scan all the time, not only while a payment request is waiting. */
  autoScan?: boolean;
  proxies?: ProxyOptions[];
  /** Adds a fake bank named test_bank. Never turn on in production. */
  simulator?: boolean;
};

export type LoginState = {
  connected: boolean;
  connecting: boolean;
  challenge?: {
    id: string;
    kind: 'captcha' | 'otp' | 'approve';
    message: string;
    image?: string;
  };
  error?: string;
};

/** A failed call rejects with an Error whose `status` is an HTTP status code. */
export type Mypay = {
  getTargets(): Promise<PaymentTarget[]>;
  createPaymentRequest(input: {
    amount: number;
    gatewayName: string;
  }): Promise<CheckoutRequest>;
  getPaymentRequest(id: string): Promise<CheckoutRequest>;
  verifyPaymentRequest(id: string): Promise<CheckoutRequest>;
  getStatus(gatewayName: string): Promise<{
    state: 'idle' | 'connecting' | 'ready' | 'scanning' | 'error' | 'disabled';
    message?: string;
    updatedAt: Date;
  }>;
  /**
   * VietinBank, BIDV, OCB and Timo need their owner to log in, as do MB Bank and ACB without
   * `solveCaptcha`. ACB asks for its SafeKey here in both cases.
   */
  startLogin(gatewayName: string): Promise<LoginState>;
  getLoginState(gatewayName: string): Promise<LoginState>;
  answerLogin(gatewayName: string, id: string, value: string): Promise<boolean>;
  /** Fakes an incoming transfer; needs simulator: true. */
  simulatePayment(input: { amount: number; content: string }): Promise<Payment>;
  stop(): Promise<void>;
};

export declare function createMypay(options: MypayOptions): Promise<Mypay>;
