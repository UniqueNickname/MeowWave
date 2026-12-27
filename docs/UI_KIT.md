# UI-kit MeowWave

**REQUIRED.** Базовый UI-kit размещается в `shared/ui`, не зависит от музыкальных моделей. Storybook или Histoire с синтетическими данными показывает каждое используемое состояние в Light/Dark, ru/en и на desktop/mobile. Перед добавлением компонента проверить публичные API и stories. Варианты задаются props, slots и композицией. Реализовывать по мере появления сценариев.

Общий контракт: размеры sm/md/lg только где применимы, variants visual policy, состояния enabled/disabled/focus/hover/error/loading, aria-label для безымянной иконки. События клавиатуры не дублируют click. Ошибки полей связываются aria-describedby, фокус после закрытия overlay восстанавливается. Mobile сохраняет aria semantics и доступную область касания. Отсутствие подходящего события или слота в таблице означает, что он не закладывается заранее.

| Компонент | Props и варианты | Events/slots, состояния и управление |
|---|---|---|
| Button | variant primary/secondary/ghost/danger, size, disabled, busy | click; default и leading; Enter/Space, busy защищает от дублей |
| IconButton | icon, label, pressed?, size, disabled, busy | click; tooltip при желании; label обязателен, touch target |
| Input | modelValue, type, label, hint, error, disabled | update:modelValue/blur; prefix/suffix; inline error, soft keyboard |
| SearchInput | modelValue, busy, suggestions? | update, submit, clear; prefix/results; Esc и safe keyboard |
| Textarea | modelValue, rows, maxLength, error | update/blur; hint; counter и доступная ошибка |
| Select | modelValue, options, disabled, error | update/open; option slot; arrows/Enter/Esc, mobile sheet по контексту |
| Checkbox | modelValue, indeterminate, disabled, label | update; label slot; Space, mixed aria |
| Switch | modelValue, disabled, label | update; label slot; Space, role=switch |
| RadioGroup | modelValue, options, orientation, disabled | update; option; стрелки и roving tabindex |
| Slider | modelValue, min/max/step, label, disabled | preview/commit; thumb label; клавиши и touch drag |
| Progress | value?, max, label, style linear/circle | default label; determinate/indeterminate; aria-valuenow при известном progress |
| Tabs | modelValue, items, orientation | change; tabs/panel; roving focus и видимая активная вкладка |
| Dialog | open, title, size, dismissible | update:open, confirm; title/body/actions, trap focus, Esc |
| Drawer | open, side bottom/start/end, size | update:open; header/body/actions, Android Back и focus restoration |
| DropdownMenu | open, actions, align | select/close; trigger/item; навигация клавишами, viewport collision |
| ContextMenu | actions, anchor | select/close; item; Shift+F10 и touch button, long press дополнительный |
| Tooltip | content, delay, placement | trigger slot; hover и focus, сведения доступны и без hover |
| Popover | open, anchor, modal? | open/close; trigger/body; dismiss и focus policy |
| Avatar | src?, name, size | fallback slot; инициалы при ошибке |
| Badge | tone, size | default; текст и семантика независимо от цвета |
| Card | interactive, surface, size | header/default/footer; click при interactive, без вложенных кнопок в кнопке |
| Skeleton | shape, size | скрыт от диктора; контейнер aria-busy, reduced motion |
| Spinner | size, label | status, без захвата фокуса |
| EmptyState | title, description?, icon? | actions, focus не меняется |
| ErrorState | code, title, retryable | retry; actions, ошибка сообщает причину |
| Toast | severity, duration, dismissible | dismiss/action; body, live region без захвата фокуса |
| Alert | severity, title? | default/actions; role alert только для срочных |
| ScrollArea | axis, scrollKey, maxHeight? | scroll; default; keyboard scroll и позиция |
| Carousel | items, label, snap, itemKey | next/previous/end; default item, arrows, touch snap, один ряд |
| ResizablePanel | value, min/max, orientation, collapsible | resize/commit/toggle; panel/handle, separator и клавиши |
| VirtualList | items, itemKey, estimateSize | rangeChange/loadMore; item, empty, высота и сохранение focus |
| VirtualGrid | items, itemKey, minCellWidth | rangeChange; item, fallback без container query |
| Divider | orientation, decorative | separator aria если имеет смысл |
| Pagination | nextCursor?, busy, hasMore | loadMore; label, disabled при отсутствии next |
| Image | src, alt, aspect | load/error; fallback, размеры без скачка layout |
| LazyImage | src, alt, aspect, priority | visible/load/error; placeholder/fallback, eager для critical |

Музыкальные представления: `entities/track` владеет TrackCard, TrackRow, TrackList, TrackCover и компактным PlaybackIndicator. `entities/release/artist/playlist/station` — AlbumCard, ReleaseCard, ArtistCard, PlaylistCard, RadioCard. `entities/download` — DownloadStatus. Действия FavoriteButton и TrackContextMenu принадлежат features. PlayerControls, PlaybackProgress, VolumeControl и LyricsView собирает global-player; QueueItem — queue-panel; MusicSection — общий виджет на Carousel. У TrackRow slots для действий, одинаковые метаданные/состояние источника в поиске, релизе, плейлисте и каталоге. Цвета, контраст и адаптивность приведены в [UI_GUIDELINES.md](UI_GUIDELINES.md).

### Используемые компоненты музыкальных списков

Публичный API `shared/ui/index.ts`: `UiAlbumCard` (квадратная обложка), `UiArtistCard` (круглое изображение), `UiMediaSlider` (один горизонтально прокручиваемый ряд, стрелки и доступные названия), `UiTrackList` (единая шапка, адаптивная сетка, режим `hideAlbum` для релиза без колонки альбома и компактный режим очереди без альбома и длительности), `UiTrackRow` (номер, кнопка play/pause по состоянию плеера, обложка, название, исполнитель, альбом, длительность, слоты actions/menu/details/feedback и событие play), `UiPlayerBar` (слоты track/transport/progress/actions/feedback, expanded-вариант с вертикальной компоновкой), `UiIconButton` (обязательное доступное название, pressed/disabled/busy), `UiSkeleton` (заглушка с reduced motion). В полной строке загрузка и лайк размещаются в `actions` перед длительностью в этом порядке, без переноса друг под друга; многоточие всегда в `menu` справа, а длительность выровнена по центру между лайком и меню. Для мыши пустое сердце и кнопка загрузки проявляются на наведении или при фокусе внутри строки; отмеченный лайк, статус готовности и спиннер загрузки видны всегда. На устройствах без наведения все доступные действия видны сразу. Если на экране есть дополнительные действия, они не разделяют лайк и загрузку. В плейлисте удаление трека находится только в его меню; стрелок изменения порядка и отдельной кнопки удаления в строке нет. Заголовок длительности выровнен со строками, а в узком режиме действия переходят на вторую строку. Компоненты не знают об IPC, аккаунтах и источниках аудио. Представления каталога преобразуют данные в props и соединяют события с существующими сценариями. Изображения могут отсутствовать; в этом случае используется тематическая заглушка, без фиктивных данных.

`UiTrackListSkeleton` и `UiMediaGridSkeleton` переиспользуют разметку строк и карточек, поэтому становятся на те же места при загрузке. На странице исполнителя заглушки популярных треков и релизов независимы: уже готовые карточки видны сразу, а треклист сохраняет место над ними до ответа. Заглушки не добавляют интерактивных элементов, анимация учитывает reduced motion. Обложка-заглушка заполняет форму настоящей обложки без второго фона. Поиск показывает полки исполнителей и релизов и список треков в порядке готовой выдачи; выбранный фильтр оставляет только соответствующую секцию. Первичная загрузка скачанных треков повторяет таблицу, не заменяя уже готовые строки.

`UiDropdownMenu` показывает второстепенные действия рядом с записью, поддерживает клавиатуру (стрелки, Home/End, Escape), закрытие вне меню и позиционирование в границах окна. `UiIconButton` поддерживает компактную плотность с обычной областью касания на touch-устройствах.

`UiDisclosure` — общий раскрываемый блок для второстепенных сведений и форм. Использует нативные `details/summary`, стандартные Enter/Space и фокус. Обычный и компактный варианты оформлены токенами тем; компактный сохраняет полноразмерную область нажатия на touch-устройствах. Содержимое остаётся смонтированным при закрытии.

`UiCollectionHeader` — тематическая шапка страницы с необязательной квадратной/круглой обложкой, типом коллекции, подзаголовком и слотом заголовка; используется для исполнителя, релиза, плейлиста и медиатеки. В широком баннере исполнителя обложка расположена по центру, а её боковые края плавно переходят в градиент преобладающего цвета. Другие шапки сохраняют свой вид. Отсутствующее изображение заменяется иконкой, а не случайной фотографией. `UiCollectionActions` содержит только действия: статусы синхронизации, счётчики загрузки и технические сообщения не добавляются рядом с кнопками. Состояние действия отражают иконка и доступные атрибуты; детали загрузки доступны в подсказке или диалоге, ошибки действия — в уведомлении. В миксах и радио действие «Сохранить как плейлист» обозначается дискетой; многоточие открывает меню действий, а не сохранение.

`UiModal` — единая оболочка модальных диалогов с анимацией, управлением закрытием и восстановлением фокуса; size=fullscreen занимает viewport для развёрнутого плеера. `UiMediaPicker` — переиспользуемая форма выбора из карточек с обложками, явным подтверждением, состоянием загрузки и ошибкой; размещается внутри `UiModal`. `UiSelect` — единственный компонент выпадающего выбора значения (включая сортировку медиатеки, язык, выбор версии, импорт и параллелизм загрузок). Селектор темы отображается только при наличии нескольких тем. Тематический combobox/listbox имеет скруглённый список в пределах viewport, минимальную ширину меню для читаемости, отметку выбранного значения, видимые hover/focus, поддержку клавиатуры, Escape и закрытие вне списка. Нативные `select` в клиентских представлениях не используются. `UiSwitch` — управляемый boolean с role=switch. Общие checkbox сохраняют native семантику и используют токены темы. Текстовые поля подсвечивают единственную границу, `UiField` — оболочку, без внутреннего outline; остальным интерактивным контролам сохраняется видимый focus.

`UiNotifications` — единый toaster (vue-sonner), монтируется в App. `notify.success/error` принимает локализованное сообщение. Уведомления справа сверху, исчезают через 3,5/6,5 секунды, не занимают место в форме. Долговременные ошибки и состояния очереди остаются доступны на соответствующих страницах.

Полосы прокрутки глобально скрыты во всех темах через [scrollbars.scss](../apps/client/src/shared/styles/scrollbars.scss). Вертикальная и горизонтальная прокрутка колёсиком, клавиатурой, касанием и программно сохраняется; правила overflow не изменяются. Блокирующий диалог переезда файлов использует общую `UiModal`; поведение операции описано в [DOWNLOADS.md](DOWNLOADS.md).

В `UiMediaSlider` слот действий заголовка отделён от кнопок перелистывания: подпись действия не переносится и не наследует квадратную ширину стрелок. Для полноэкранных сеток используется отступ страницы, без двойного вложенного отступа.

Ambient Glass v2: для Windows при ширине больше 46rem общие элементы используют семантические роли `--ag-*` из `shared/theme/editions.scss`, извлечённые из кадров Penpot 09 и 23–26. Основные размеры: кнопка 42 px, поле 46 px, флажок 24 px, переключатель 42 × 24 px, строка трека 58 px и обложка 44 px. Текст карточки и строки использует роль Action 15/22; подпись Meta 13/18. Существующие платформенные команды, состояния и мобильные стили сохраняются.

В десктопной сетке шире 46rem верхняя панель и плеер всегда остаются в пределах viewport. Прокручиваются только внутренние области медиатеки, основного контента и очередей; невидимые подписи для скринридера не расширяют документ. При двухколоночной компоновке загрузок список и сводка прокручиваются независимо; при недостаточной ширине панели размещаются друг под другом и прокручиваются внутри основного контента. Узкая одноколоночная оболочка и отдельный Android-интерфейс сохраняют прежнее поведение.

В десктопной оболочке Windows роли стекла для поиска, аккаунта, медиатеки, плеера и правой панели разделены. При эталонном размере 1866 × 900 ширина медиатеки 264/84 px, правой панели 434 px; верхняя зона 68 px, плеер 96 px. Ширина стеклянного блока настроек и аккаунта определяется содержимым, с симметричными внешними отступами; длинное имя ограничено и сокращается многоточием. Каскад обложек микса переиспользует существующий стор изображений, без новых запросов при смене ширины. Строки очереди отображают измеренное качество с прежней проверкой наличия файла; неподтверждённый формат не выдумывается.
