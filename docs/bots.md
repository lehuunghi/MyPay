# Notifications: Telegram, Discord and email

Open **Notifications** (**Thông báo**) on the dashboard and choose Telegram, Discord or Email. Changes apply at once, and Mypay sends a test message after you add one. Add as many as you like, for example one Telegram group for the staff and one mailbox for yourself.

![The Notifications page](images/notifications.png)

Each of them can tell you about:

- **New payments**, all of them or only from an amount, or only those matching a description or account regex.
- **Bank errors**: once when a bank fails 6 times in a row or needs you to log in again, and once when it works again.
- **The report of the day**: how much each account received, at the hour you choose (Vietnam time). The report at 0:00 is about the day that just ended.

Messages are in Vietnamese or English.

## Telegram

![The Connect Telegram dialog](images/add-telegram.png)

1. In Telegram, open [@BotFather](https://t.me/BotFather), send `/newbot` and choose a name.
2. Paste the token it gives you into Mypay.
3. Press **Open the bot** and then **Start**, or press **Add it to a group**. Mypay finds the chat by itself.
4. Press **Save**.

For a channel, make the bot an administrator and post the code shown by Mypay in the channel.

Commands, for the connected chat:

| Command | Answer |
| ------- | ------ |
| `/today` | Money received today, per account |
| `/week` | Money received in the last 7 days |
| `/latest` | The 5 latest transactions |
| `/banks` | Status of each bank |
| `/pause 10` | Pause continuous scans for 10 minutes (5 by default, 60 at most) |
| `/resume` | Resume the scans |
| `/chatid`, `/userid` | The IDs for `config.yml`, for anyone |

Everybody in a connected group can read the payments with these commands. They only show payments that this notification reports: none if **New payments** is off, and only those that fit its conditions. (The daily report comes whenever you chose an hour for it. When Mypay restarts in the minute it is due, there is none that day.) `/pause` and `/resume` (also `/stopCron` and `/startCron`) only work for the person who connected the bot and for users in `admin_ids`. Connecting another chat replaces them with the person who connected it, or with nobody when that chat is a channel, which does not tell who wrote. When the pause ends, scanning starts even if it was turned off in **Settings**.

Only one program can read a Telegram bot, so do not use the same bot for something else. Without `SERVICE_DOMAIN`, Mypay asks Telegram for messages. With it, Mypay registers `https://<SERVICE_DOMAIN>/bot/telegram`; the domain needs valid HTTPS and must point to Mypay.

## Discord

In Discord, open **Edit channel → Integrations → Webhooks → New webhook**, press **Copy webhook URL** and paste it into Mypay. A Discord webhook only sends messages, it has no commands.

## Email

**Gmail** does not accept your normal password here. Turn on 2-Step Verification, create an [app password](https://myaccount.google.com/apppasswords) and paste it. Gmail limits how many emails an account may send in a day (about 500), so use Telegram for a busy shop.

**Mail on your own domain**: enter the address and the password of the mailbox. Mypay tries `smtp.` and `mail.` of the domain on ports 465 and 587. If it finds nothing, open **More options** and enter the mail server your provider gives you:

| Provider | Mail server | Port |
| -------- | ----------- | ---- |
| Google Workspace | `smtp.gmail.com`, with an app password | 465 |
| Zoho Mail | `smtp.zoho.com` | 465 |
| cPanel and most hosting companies | `mail.your-domain.com` | 465 |

The connection is always encrypted. Microsoft 365 and Outlook.com no longer accept passwords for this, so they do not work.

## In config.yml

The dashboard writes the `bots` section of `config/config.yml`. You can also edit it by hand and restart Mypay (`docker compose restart app`, or `./mypay install` for the app):

```yml
bots:
  telegram_1:
    type: 'TELEGRAM'
    token: 'BOT_TOKEN'
    chat_chanel_id: 'CHAT_ID'
    language: vi # or en, the default
    payments: true
    alerts: true
    min_amount: 100000 # optional
    report_hour: 21 # optional, 0-23
    conditions: # optional
      content_regex: '.*'
      account_regex: '.*'
    admin_ids:
      - 'TELEGRAM_USER_ID'
  discord_1:
    type: 'DISCORD'
    chat_chanel_id: 'WEBHOOK_ID'
    token: 'WEBHOOK_TOKEN'
  email_1:
    type: 'EMAIL'
    password: 'APP_PASSWORD'
    mail:
      address: 'you@gmail.com'
      host: 'smtp.gmail.com'
      port: 465 # any other port uses STARTTLS
      to: ['you@gmail.com', 'staff@example.com']
```

The field really is spelled `chat_chanel_id`; it is kept for existing settings files.
