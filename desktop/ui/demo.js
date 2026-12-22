// The made-up feed for screenshots (HIVOTHREADS_DEMO=1): every name, post and number here is invented.
const I = {
  home: '<svg class="f" viewBox="0 0 24 24"><path d="M4 10.5 12 4l8 6.5V20h-5.5v-5.5h-5V20H4z"/></svg>',
  search: '<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/></svg>',
  plus: '<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>',
  heart: '<svg viewBox="0 0 24 24"><path d="M12 20S3.5 15 3.5 9.2C3.5 6.300 5.600 4.500 8 4.500c1.700 0 3.200 1 4 2.500.8-1.500 2.300-2.500 4-2.500 2.400 0 4.500 1.800 4.500 4.700C20.500 15 12 20 12 20z"/></svg>',
  user: '<svg viewBox="0 0 24 24"><circle cx="12" cy="8" r="3.800"/><path d="M4.500 20c.6-3.800 3.500-5.500 7.500-5.500s6.900 1.700 7.500 5.500"/></svg>',
  talk: '<svg viewBox="0 0 24 24"><path d="M20.500 20.500 19 16a8 8 0 1 0-3 3z"/></svg>',
  again: '<svg viewBox="0 0 24 24"><path d="M17 3.500 20 6.500l-3 3M20 6.500H7.500a3.500 3.500 0 0 0-3.500 3.500v1M7 20.500l-3-3 3-3M4 17.500h12.500A3.500 3.500 0 0 0 20 14v-1"/></svg>',
  send: '<svg viewBox="0 0 24 24"><path d="M21 4 3.500 9.500l7 3.500L14 20.500z"/><path d="m10.500 13 5-4"/></svg>',
};
const PICS = {
  sea: '<svg viewBox="0 0 560 236" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="s" x2="0" y2="1"><stop stop-color="#ffb88c"/><stop offset="1" stop-color="#de6262"/></linearGradient></defs><path fill="url(#s)" d="M0 0h560v236H0z"/><circle cx="390" cy="104" r="34" fill="#fff3d6"/><path fill="#3b4a6b" d="M0 140 90 84l70 44 82-66 116 78h202v20H0z"/><path fill="#24304d" d="M0 156h560v80H0z"/><path fill="#ffd9a8" opacity=".5" d="M340 166h100v4H340zm14 14h72v3h-72zm-22 16h112v3H332z"/></svg>',
  desk: '<svg viewBox="0 0 560 236" preserveAspectRatio="xMidYMid slice"><path fill="#dfe7e1" d="M0 0h560v236H0z"/><path fill="#b98f63" d="M0 180h560v56H0z"/><rect x="176" y="62" width="208" height="122" rx="9" fill="#2c3338"/><rect x="186" y="72" width="188" height="96" rx="4" fill="#8fd3c7"/><path fill="#5a9f94" d="m186 150 52-42 40 30 34-22 62 40v12H186z"/><rect x="440" y="120" width="52" height="62" rx="8" fill="#e76f51"/><path d="M492 134c22 0 22 32 0 32" fill="none" stroke="#e76f51" stroke-width="9"/><path fill="#4a7c59" d="M84 126c-34-10-34-54-6-66 2 20 10 26 14 34 6-20 26-34 40-26-2 32-20 54-40 58z"/><rect x="64" y="126" width="56" height="56" rx="6" fill="#f4f1de"/></svg>',
};
// [name, colour, letters, time, text, picture, likes, replies, reposts, liked]
const MIX = {
  work: [
    ['studio.bereg', '#e5574d', 'СБ', '12 мин', 'Собрали новый стенд за два дня. Показываем, что получилось ☕', 'desk', '1,2 тыс.', 84, 31, 1],
    ['mila.pishet', '#7b61ff', 'МП', '34 мин', 'Лучшее правило для текстов: прочитать вслух. Где запнулись, там и переписать.', '', 418, 52, 27, 0],
    ['gorod.utrom', '#2a9df4', 'ГУ', '1 ч', 'Вчера на набережной был вот такой закат.', 'sea', '3,4 тыс.', 129, 96, 0],
  ],
  own: [
    ['gorod.utrom', '#2a9df4', 'ГУ', '8 мин', 'Доброе утро! Сегодня без ветра, можно идти пешком.', 'sea', 962, 41, 18, 1],
    ['kot.i.kniga', '#22b07d', 'КК', '25 мин', 'Дочитала роман, который начинала три раза. На третий он оказался отличным.', '', 207, 36, 5, 0],
    ['studio.bereg', '#e5574d', 'СБ', '2 ч', 'Рабочий стол недели: растение снова победило порядок.', 'desk', '1,1 тыс.', 73, 22, 0],
  ],
};
const id = decodeURIComponent(location.hash.slice(1));
const feed = MIX[['a2', 'a5'].includes(id) ? 'own' : 'work'];
document.getElementById('side').innerHTML = `<span class="on">${I.home}</span><span>${I.search}</span><span class="plus">${I.plus}</span><span>${I.heart}<i></i></span><span>${I.user}</span>`;
document.getElementById('feed').innerHTML = `<div class="new"><span class="av" style="--c:#8a8a8a">Я</span><em>Что нового?</em><u>Опубликовать</u></div>`
  + feed.map(([n, c, l, t, text, pic, a, b, r, liked]) => `<article class="post"><span class="av" style="--c:${c}">${l}</span><div><div class="who">${n} <time>${t}</time><s>•••</s></div><p>${text}</p>${pic ? `<div class="pic">${PICS[pic]}</div>` : ''}<div class="act"><span class="${liked ? 'liked' : ''}">${I.heart}${a}</span><span>${I.talk}${b}</span><span>${I.again}${r}</span><span>${I.send}</span></div></div></article>`).join('');
