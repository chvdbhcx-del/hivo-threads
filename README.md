<p align="right"><b>Русский</b> · <a href="README.en.md">English</a></p>

<p align="center"><img src="docs/screens/icon.png" width="96" alt=""></p>

<h1 align="center">Hivo Threads</h1>

<p align="center"><b>Все ваши аккаунты Threads в одном окне.</b><br>
До 30 аккаунтов, у каждого свой вход и свой прокси или WireGuard.</p>

<p align="center">
<a href="https://github.com/chvdbhcx-del/hivo-threads/releases/latest"><img src="https://img.shields.io/github/v/release/chvdbhcx-del/hivo-threads?label=%D0%B2%D0%B5%D1%80%D1%81%D0%B8%D1%8F&color=000000&labelColor=3a3f47" alt="Версия"></a>
<img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4?labelColor=3a3f47" alt="Windows 10 и 11">
<img src="https://img.shields.io/badge/%D0%BB%D0%B8%D1%86%D0%B5%D0%BD%D0%B7%D0%B8%D1%8F-%D0%BD%D0%B5%20%D1%83%D0%BA%D0%B0%D0%B7%D0%B0%D0%BD%D0%B0-6e7681?labelColor=3a3f47" alt="Лицензия не указана">
</p>

<p align="center"><a href="https://github.com/chvdbhcx-del/hivo-threads/releases/latest/download/HivoThreads-setup.exe"><b>Скачать для Windows</b></a></p>

<p align="center">
<a href="#кому-это-нужно">Кому это нужно</a> · <a href="#что-hivo-threads-добавляет-к-threads">Возможности</a> · <a href="#прокси">Прокси</a> · <a href="#ограничения">Ограничения</a> · <a href="#лицензия">Лицензия</a>
</p>

## Скачать

| | Что | Файл |
|---|---|---|
| **Windows** | Windows 10/11 x64 | [HivoThreads-setup.exe](https://github.com/chvdbhcx-del/hivo-threads/releases/latest/download/HivoThreads-setup.exe) |

Установщик не подписан. Если SmartScreen ругается: «Подробнее» → «Выполнить в любом случае». Ставится в папку пользователя, права администратора не нужны. Новые версии приложение находит само и ставит по кнопке «Установить» (версию 0.1.0 нужно один раз обновить вручную). Старые сборки: [все релизы](https://github.com/chvdbhcx-del/hivo-threads/releases).

<p align="center"><img src="docs/screens/desktop-main.png" width="100%" alt="Hivo Threads на Windows: полоса аккаунтов слева, лента Threads справа"></p>

<p align="center"><img src="docs/screens/desktop-welcome.png" width="100%" alt="Приветственное окно при первом запуске"></p>

<p align="center"><img src="docs/screens/grid-desktop-main.png" width="100%" alt="Новый аккаунт с прокси, прокси и WireGuard, пул VPN и прокси, тёмная тема"></p>

<sub>Скриншоты в демо-режиме: аккаунты, посты и адреса прокси выдуманные. На месте Threads нарисована похожая лента, в приложении там открывается настоящий сайт. Окно 1440×900.</sub>

## Кому это нужно

Тем, кто ведёт несколько аккаунтов Threads: SMM, агентства, магазины, авторы с рабочим и личным профилем. Вместо нескольких браузеров и постоянных выходов и входов одно окно, где каждый аккаунт уже открыт и выходит в интернет через свой адрес.

Внутри открывается обычный сайт [threads.com](https://www.threads.com/): лента, посты, ответы и поиск работают как в браузере. Вход тоже обычный, через Instagram.

## Что Hivo Threads добавляет к Threads

### Много аккаунтов

- **Все аккаунты в одном окне.** Полоса слева: цвет, инициалы, подпись и счётчик. `Ctrl+K` быстро открывает аккаунт по имени.
- **Аккаунты не мешают друг другу.** У каждого свои куки, хранилище и вход, как в разных браузерах. Вход сохраняется после перезагрузки компьютера.
- **Группы**, например «Работа» и «Личное»: выбранная группа оставляет на полосе только свои аккаунты. У группы могут быть свои уведомления и тихие часы.
- **Спящий режим**: загружены только последние открытые аккаунты, остальные не занимают память и по очереди просыпаются, чтобы обновить счётчик. Нужный аккаунт можно отметить «Не усыплять».
- **Уведомления** с именем аккаунта, когда в нём становится больше непрочитанного, и **тихие часы**.
- **Блокировка** окна паролем: при запуске, по кнопке и когда вас долго нет.
- **Резервная копия** аккаунтов, прокси и настроек в файл. Входы в неё не попадают, а прокси записываются с паролями.
- Тёмная тема, трей, автозапуск, масштаб страниц.

<p align="center"><img src="docs/screens/grid-desktop-accounts.png" width="100%" alt="Настройки, группы аккаунтов, быстрый переход, спящий режим, тихие часы, блокировка"></p>

### Прокси

Прокси задаётся на всё приложение или отдельно на любой аккаунт, в том числе ещё до входа. Подходят те же форматы, что и в других приложениях Hivo:

```
socks5://логин:пароль@1.2.3.4:1080
http://логин:пароль@1.2.3.4:3128
1.2.3.4:1080:логин:пароль
```

- **SOCKS5 и HTTP с логином и паролем.** Перед сохранением приложение проверяет, что через прокси открывается Threads.
- **WireGuard**: вставьте конфиг `.conf`. Драйвер и права администратора не нужны, на остальные программы это не влияет.
- **Пул VPN и прокси**: загрузите много конфигов или список прокси. Каждый аккаунт из пула получит свой выход и сам сменит его через заданное число дней, при желании в той же стране.
- **Если прокси не работает, аккаунт остаётся без сети**, а не выходит в интернет с вашего адреса.

### Приватность

- Страницы Threads не видят папки и файлы на компьютере: только то, что вы сами выбрали, перетащили или вставили. Файлы можно запретить совсем.
- Внешние ссылки из постов открываются в вашем обычном браузере, а не в аккаунте. Обычный браузер выходит в интернет без прокси аккаунта.
- Приложение ничего не собирает. Кроме Threads, оно обращается к GitHub за новой версией и к ipinfo.io, когда проверяет IP выходов из пула. Запрос новой версии идёт напрямую, без прокси.

## Ограничения

- Это неофициальный клиент. Он не связан с Meta и показывает веб-версию Threads. Если Meta изменит сайт, часть функций может перестать работать до исправления.
- Прокси не гарантирует, что Threads или Instagram не попросят подтвердить вход или не ограничат аккаунт.
- Счётчик и уведомления берутся из заголовка страницы. Если сайт не пишет туда число, их не будет.
- О новой версии приложение сообщает само, но установщик нужно скачать и запустить вручную. Аккаунты и входы при этом сохраняются.
- Есть только версия для Windows.

## Семейство Hivo

Все клиенты Hivo в одном стиле: шестиугольник-соты и символ сервиса.

<table><tr>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/hivogram-builds"><img src="docs/brand/hivogram.png" width="72" alt="Hivogram"><br><b>Hivogram</b></a><br><sub>клиент Telegram</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/gemspaceallinone"><img src="docs/brand/hovi.png" width="72" alt="Hivo Space"><br><b>Hivo Space</b></a><br><sub>клиент GemSpace</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/maxpatcher"><img src="docs/brand/hivomax.png" width="72" alt="Hivo Max"><br><b>Hivo Max</b></a><br><sub>клиент Max</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/whatsaihelper"><img src="docs/brand/hivowa.png" width="72" alt="Hivo WA"><br><b>Hivo WA</b></a><br><sub>клиент WhatsApp</sub></td>
<td align="center" width="20%"><a href="#"><img src="docs/brand/hivothreads.png" width="72" alt="Hivo Threads"><br><b>Hivo Threads</b></a><br><sub>клиент Threads · <b>этот</b></sub></td>
</tr></table>

## Лицензия

Лицензия пока не указана. Threads и Instagram являются товарными знаками Meta.

Код приложения: [desktop/README.md](desktop/README.md).
