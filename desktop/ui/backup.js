// Резервная копия: «Сохранить в файл» (Downloads\\Hivo Threads) and «Восстановить из файла».
(() => {
  $('#bkSave').addEventListener('click', async () => {
    try { const path = await invoke('backup_export'); toast(`Сохранено: ${path}`); } catch (e) { toast(String(e), { error: true }); }
  });
  $('#bkLoad').addEventListener('click', () => $('#bkFile').click());
  $('#bkFile').addEventListener('change', async (e) => {
    const f = e.target.files && e.target.files[0]; e.target.value = '';
    if (!f) return;
    if (!(await hvDialog({ title: 'Восстановить из файла?', text: `«${f.name}»: аккаунты из файла добавятся или обновятся, группы и настройки заменятся. Аккаунты, которых нет в файле, останутся.`, ok: 'Восстановить' }))) return;
    try { const msg = await invoke('backup_restore', { json: await f.text() }); await hvDialog({ title: 'Готово', text: msg, ok: 'Понятно', cancel: null }); } catch (err) { toast(String(err), { error: true }); }
  });
})();
