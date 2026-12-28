// Links to the demo and to the same page in the other language. Both languages use the same file names.
(() => {
  const vietnamese = document.documentElement.lang === 'vi';
  const link = document.createElement('a');
  link.className = 'language';
  link.lang = vietnamese ? 'en' : 'vi';
  link.textContent = vietnamese ? 'English' : 'Tiếng Việt';
  link.href = `../${link.lang}/${location.pathname.split('/').pop() || 'index.html'}`;
  const demo = document.createElement('a');
  demo.className = 'language';
  demo.textContent = vietnamese ? 'Dùng thử' : 'Demo';
  demo.href = '../demo/';
  document.querySelector('.right-buttons').prepend(demo, link);
})();
