'use strict';
const el = id => document.getElementById(id);
const show = (id, value) => { el(id).textContent = value; };
let until = 0;
function tick() {
  if (!until) return;
  const left = Math.ceil((until - Date.now()) / 1000);
  if (left <= 0) {
    el('details').hidden = true;
    show('status', 'Đã hết thời gian thanh toán');
    until = 0;
  } else {
    show('status', 'Còn ' + Math.floor(left/60) + ':' + String(left%60).padStart(2,'0') + ' để thanh toán');
  }
}
el('copy').onclick = async () => {
  try {
    await navigator.clipboard.writeText(el('code').textContent);
    show('copy','Đã sao chép');
  } catch { show('copy','Vui lòng sao chép nội dung ở trên'); }
};
async function refresh() {
  try {
    const response = await fetch(location.pathname.replace(/\/$/,'')+'/status', {cache:'no-store',credentials:'omit',signal:AbortSignal.timeout(9000)});
    if (!response.ok) throw Error();
    const p = await response.json();
    show('shop',p.shop);
    show('amount',new Intl.NumberFormat('vi-VN').format(p.amount)+' ₫');
    el('test').hidden = !p.test;
    if (p.logo) { el('logo').src=p.logo; el('logo').hidden=false; }
    until = 0;
    el('details').hidden = !p.details;
    if (p.details) {
      for (const id of ['bank','account','name']) show(id,p.details[id]);
      show('code',p.code);
      if (el('qr').getAttribute('src') !== p.details.qr) el('qr').src = p.details.qr;
      show('hint','Chuyển đúng số tiền và nội dung. Trang sẽ tự cập nhật.');
      until = Date.parse(p.expiresAt);
      tick();
    } else {
      const paid = p.status === 'success';
      show('status',paid?'Đã thanh toán':p.review?'Đang chờ đối soát':!p.available?'Tạm ngừng nhận tiền':'Đơn đã hết hạn');
      show('hint',p.code+' · '+(paid?'Cảm ơn bạn!':'Không chuyển thêm tiền. Vui lòng liên hệ cửa hàng.'));
      if (paid || p.status==='expired' && !p.review) return;
    }
  } catch {
    until = 0;
    el('details').hidden=true;
    show('status','Không thể kiểm tra đơn hàng');
    show('hint','Vui lòng chờ kết nối lại trước khi thanh toán.');
  }
  setTimeout(refresh,document.hidden?15000:4000);
}
setInterval(tick,1000);
refresh();
