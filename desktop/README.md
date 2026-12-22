# Hivo Threads для Windows

Tauri 2 и WebView2, без фреймворков. Описание для пользователей: [README в корне](../README.md).

- `src/main.rs`: окно, аккаунты (свой профиль WebView2 у каждого), сон, счётчики, уведомления, команды.
- `src/net.rs`, `src/wg.rs`, `src/pool.rs`: прокси, WireGuard и пул. Браузер аккаунта знает только наш порт SOCKS5
  на 127.0.0.1, вход на прокси с логином и паролем делает само приложение. Не работает прокси: порт отвечает отказом,
  напрямую ничего не уходит.
- `src/guard.rs`: что страница Threads может трогать на компьютере. `src/lock.rs`: блокировка. `src/update.rs`: новые версии.
- `ui/`: полоса (`index.html`), настройки (`settings.html`), блокировка (`lock.html`), демо-лента (`demo.html`).

```
cargo test
npm install -g @tauri-apps/cli@2
tauri build --bundles nsis
```

`HIVOTHREADS_DEMO=1` показывает вместо threads.com выдуманную ленту и ничего не отправляет в сеть.

Снимки для README: `node docs/preview/shoot.mjs`, затем `python3 docs/make-grids.py` (из корня репозитория).
