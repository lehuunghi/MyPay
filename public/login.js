translatePage();
const form = document.querySelector('#password-form');
const errorElement = document.querySelector('#password-error');

form.addEventListener('submit', async (event) => {
  event.preventDefault();
  const submit = form.querySelector('button');
  submit.disabled = true;
  errorElement.classList.add('hidden');
  form.elements.password.removeAttribute('aria-invalid');
  try {
    const response = await request('/api/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Mypay-OTP': form.elements.otp.value.trim() },
      body: JSON.stringify({ password: form.elements.password.value }),
    });
    if (response.ok) {
      location.assign('/');
      return;
    }
    form.elements.otp.value = '';
    const data = await response.json().catch(() => ({}));
    throw new Error(translateMessage(data.message) || t('Could not log in'));
  } catch (error) {
    errorElement.textContent = error.message;
    errorElement.classList.remove('hidden');
    form.elements.password.setAttribute('aria-invalid', 'true');
    form.elements.password.select();
  } finally {
    submit.disabled = false;
  }
});

document.querySelector('#show-password').addEventListener('change', (event) => {
  form.elements.password.type = event.target.checked ? 'text' : 'password';
});

document.querySelector('#language').addEventListener('click', () => {
  prefs.set('lang', prefs.get('lang') === 'en' ? 'vi' : 'en');
  location.reload();
});
