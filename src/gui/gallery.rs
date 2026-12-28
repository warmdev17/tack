use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::rc::Rc;

use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use lru::LruCache;

use crate::cache::CacheManager;
use crate::gui::worker::ThumbWorker;
use crate::model::HistoryItem;

const INITIAL_PAGE: usize = 40;
const PAGE_STEP: usize = 40;

#[derive(Clone)]
struct BoundCard {
    slot_idx: Rc<Cell<Option<usize>>>,
    root: gtk::Box,
    picture: gtk::Picture,
    badge: gtk::Label,
    star_label: gtk::Label,
    mark_label: gtk::Label,
    title: gtk::Label,
    meta: gtk::Label,
}

#[derive(Clone)]
pub struct GalleryView {
    pub container: gtk::ScrolledWindow,
    pub grid: gtk::GridView,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    worker: Rc<ThumbWorker>,
    items: Rc<RefCell<Vec<HistoryItem>>>,
    item_map: Rc<RefCell<HashMap<String, HistoryItem>>>,
    bound_cards: Rc<RefCell<HashMap<usize, BoundCard>>>,
    bound_pictures: Rc<RefCell<HashMap<String, Vec<gtk::Picture>>>>,
    texture_cache: Rc<RefCell<LruCache<String, gdk::Texture>>>,
    marked_ids: Rc<RefCell<HashSet<String>>>,
    favorite_ids: Rc<RefCell<BTreeSet<String>>>,
}

fn update_card_indicators(
    bound: &BoundCard,
    item_id: &str,
    marked_ids: &RefCell<HashSet<String>>,
    favorite_ids: &RefCell<BTreeSet<String>>,
) {
    let is_fav = favorite_ids.borrow().contains(item_id);
    let is_marked = marked_ids.borrow().contains(item_id);
    bound.star_label.set_visible(is_fav);
    bound.mark_label.set_visible(is_marked);
    if is_marked {
        bound.root.add_css_class("thumb-marked");
    } else {
        bound.root.remove_css_class("thumb-marked");
    }
}

#[derive(Clone)]
struct CardBindCtx {
    bound_pictures: Rc<RefCell<HashMap<String, Vec<gtk::Picture>>>>,
    texture_cache: Rc<RefCell<LruCache<String, gdk::Texture>>>,
    marked_ids: Rc<RefCell<HashSet<String>>>,
    favorite_ids: Rc<RefCell<BTreeSet<String>>>,
    worker: Rc<ThumbWorker>,
}

fn bind_card_to_item(bound: &BoundCard, slot_idx: usize, item: &HistoryItem, ctx: &CardBindCtx) {
    bound.root.set_widget_name(&item.id);
    bound.picture.set_widget_name(&item.id);
    bound.title.set_text(&item.label);
    bound.meta.set_text(&item.summary_line());

    bound.badge.remove_css_class("badge-saved");
    bound.badge.remove_css_class("badge-clip");
    bound.badge.remove_css_class("badge-both");
    bound.badge.remove_css_class("badge-video");
    if item.is_video() {
        bound.badge.set_text(item.source_badge());
        bound.badge.add_css_class("badge-video");
    } else if item.is_saved_and_clipped() {
        bound.badge.set_text("SAVED · CLIP");
        bound.badge.add_css_class("badge-both");
    } else if item.is_saved() {
        bound.badge.set_text("SAVED");
        bound.badge.add_css_class("badge-saved");
    } else {
        bound.badge.set_text("CLIP");
        bound.badge.add_css_class("badge-clip");
    }

    update_card_indicators(bound, &item.id, &ctx.marked_ids, &ctx.favorite_ids);

    ctx.bound_pictures
        .borrow_mut()
        .entry(item.id.clone())
        .or_default()
        .push(bound.picture.clone());

    if let Some(tex) = ctx.texture_cache.borrow_mut().get(&item.id).cloned() {
        bound.picture.set_paintable(Some(&tex));
    } else {
        bound.picture.set_paintable(gdk::Paintable::NONE);
        ctx.worker.enqueue_thumb(slot_idx, item.clone());
    }
}

impl GalleryView {
    pub fn new(
        cache: CacheManager,
        worker: Rc<ThumbWorker>,
        marked_ids: Rc<RefCell<HashSet<String>>>,
        favorite_ids: Rc<RefCell<BTreeSet<String>>>,
        on_selection_changed: Rc<dyn Fn(Option<usize>)>,
        on_activate: Rc<dyn Fn(usize)>,
    ) -> Self {
        let store = gio::ListStore::new::<gtk::StringObject>();
        let selection = gtk::SingleSelection::new(Some(store.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);

        let items: Rc<RefCell<Vec<HistoryItem>>> = Rc::new(RefCell::new(Vec::new()));
        let item_map: Rc<RefCell<HashMap<String, HistoryItem>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let bound_cards: Rc<RefCell<HashMap<usize, BoundCard>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let bound_pictures: Rc<RefCell<HashMap<String, Vec<gtk::Picture>>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let texture_cache: Rc<RefCell<LruCache<String, gdk::Texture>>> =
            Rc::new(RefCell::new(LruCache::new(NonZeroUsize::new(512).unwrap())));

        let factory = gtk::SignalListItemFactory::new();

        factory.connect_setup({
            let item_map = Rc::clone(&item_map);
            let cache = cache.clone();
            move |_factory, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();

                let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
                card.add_css_class("thumb-card");
                card.set_size_request(200, 188);

                let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
                frame.add_css_class("thumb-frame");
                frame.set_halign(gtk::Align::Fill);
                frame.set_valign(gtk::Align::Fill);
                frame.set_vexpand(true);
                frame.set_overflow(gtk::Overflow::Hidden);

                let picture = gtk::Picture::new();
                picture.set_content_fit(gtk::ContentFit::Contain);
                picture.set_can_shrink(true);
                picture.set_hexpand(true);
                picture.set_vexpand(true);
                frame.append(&picture);

                let footer_top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let badge = gtk::Label::new(None);
                let title = gtk::Label::new(None);
                title.add_css_class("thumb-label");
                title.set_xalign(0.0);
                title.set_hexpand(true);
                title.set_ellipsize(pango::EllipsizeMode::Middle);
                title.set_single_line_mode(true);
                let star_label = gtk::Label::new(Some("★"));
                star_label.add_css_class("badge-star");
                star_label.set_visible(false);
                let mark_label = gtk::Label::new(Some("✓"));
                mark_label.add_css_class("badge-mark");
                mark_label.set_visible(false);
                footer_top.append(&badge);
                footer_top.append(&title);
                footer_top.append(&star_label);
                footer_top.append(&mark_label);

                let meta = gtk::Label::new(None);
                meta.add_css_class("thumb-meta");
                meta.set_xalign(0.0);
                meta.set_ellipsize(pango::EllipsizeMode::End);
                meta.set_single_line_mode(true);

                card.append(&frame);
                card.append(&footer_top);
                card.append(&meta);

                let drag = gtk::DragSource::new();
                drag.set_actions(gdk::DragAction::COPY);
                let card_for_drag = card.clone();
                let item_map_drag = Rc::clone(&item_map);
                let cache_drag = cache.clone();
                drag.connect_prepare(move |_src, _x, _y| {
                    let id = card_for_drag.widget_name().to_string();
                    let item = item_map_drag.borrow().get(&id).cloned()?;
                    let path = cache_drag.materialize_export(&item).ok()?;
                    let file = gio::File::for_path(&path);
                    let list = gdk::FileList::from_array(&[file]);
                    Some(gdk::ContentProvider::for_value(&list.to_value()))
                });
                card.add_controller(drag);

                unsafe {
                    card.set_data(
                        "tack-bound",
                        BoundCard {
                            slot_idx: Rc::new(Cell::new(None)),
                            root: card.clone(),
                            picture,
                            badge,
                            star_label,
                            mark_label,
                            title,
                            meta,
                        },
                    );
                }

                list_item.set_child(Some(&card));
            }
        });

        factory.connect_bind({
            let items = Rc::clone(&items);
            let bound_cards = Rc::clone(&bound_cards);
            let bound_pictures = Rc::clone(&bound_pictures);
            let texture_cache = Rc::clone(&texture_cache);
            let marked_ids = Rc::clone(&marked_ids);
            let favorite_ids = Rc::clone(&favorite_ids);
            let worker = Rc::clone(&worker);
            move |_factory, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(str_obj) = list_item.item().and_downcast::<gtk::StringObject>() else {
                    return;
                };
                let Ok(slot_idx) = str_obj.string().parse::<usize>() else {
                    return;
                };
                let Some(child) = list_item.child() else {
                    return;
                };
                let Some(bound) =
                    (unsafe { child.data::<BoundCard>("tack-bound").map(|p| p.as_ref().clone()) })
                else {
                    return;
                };

                bound.slot_idx.set(Some(slot_idx));
                bound_cards.borrow_mut().insert(slot_idx, bound.clone());

                let Some(item) = items.borrow().get(slot_idx).cloned() else {
                    return;
                };

                let ctx = CardBindCtx {
                    bound_pictures: Rc::clone(&bound_pictures),
                    texture_cache: Rc::clone(&texture_cache),
                    marked_ids: Rc::clone(&marked_ids),
                    favorite_ids: Rc::clone(&favorite_ids),
                    worker: Rc::clone(&worker),
                };
                bind_card_to_item(&bound, slot_idx, &item, &ctx);
            }
        });

        factory.connect_unbind({
            let bound_cards = Rc::clone(&bound_cards);
            let bound_pictures = Rc::clone(&bound_pictures);
            let worker = Rc::clone(&worker);
            move |_factory, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(child) = list_item.child() else {
                    return;
                };
                let Some(bound) =
                    (unsafe { child.data::<BoundCard>("tack-bound").map(|p| p.as_ref().clone()) })
                else {
                    return;
                };
                if let Some(old_idx) = bound.slot_idx.take() {
                    let mut cards = bound_cards.borrow_mut();
                    if cards.get(&old_idx).is_some_and(|b| b.root == bound.root) {
                        cards.remove(&old_idx);
                    }
                }
                let old_id = bound.picture.widget_name().to_string();
                bound.root.set_widget_name("");
                bound.picture.set_widget_name("");
                bound.picture.set_paintable(gdk::Paintable::NONE);
                if !old_id.is_empty() {
                    worker.cancel_thumb(&old_id);
                    let mut map = bound_pictures.borrow_mut();
                    if let Some(pics) = map.get_mut(&old_id) {
                        pics.retain(|p| p != &bound.picture);
                        if pics.is_empty() {
                            map.remove(&old_id);
                        }
                    }
                }
            }
        });

        let grid = gtk::GridView::new(Some(selection.clone()), Some(factory));
        grid.add_css_class("tack-grid");
        grid.set_min_columns(1);
        grid.set_max_columns(10);
        grid.set_single_click_activate(false);

        let worker_sel = Rc::clone(&worker);
        selection.connect_selected_notify(move |sel| {
            let pos = sel.selected();
            if pos == gtk::INVALID_LIST_POSITION {
                on_selection_changed(None);
            } else {
                worker_sel.set_anchor(pos as usize);
                on_selection_changed(Some(pos as usize));
            }
        });

        grid.connect_activate(move |_gv, pos| {
            on_activate(pos as usize);
        });

        let container = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(&grid)
            .build();
        container.add_css_class("gallery-scroll");

        {
            let store_scroll = store.clone();
            let items_scroll = Rc::clone(&items);
            container.vadjustment().connect_value_changed(move |adj| {
                if adj.page_size() <= 1.0 || adj.value() <= 1.0 {
                    return;
                }
                let total = items_scroll.borrow().len();
                let current = store_scroll.n_items() as usize;
                if current < total && (adj.upper() - (adj.value() + adj.page_size())) < 400.0 {
                    let target = (current + PAGE_STEP).min(total);
                    let extra: Vec<gtk::StringObject> = (current..target)
                        .map(|i| gtk::StringObject::new(&i.to_string()))
                        .collect();
                    if !extra.is_empty() {
                        store_scroll.splice(current as u32, 0, &extra);
                    }
                }
            });
        }

        Self {
            container,
            grid,
            store,
            selection,
            worker,
            items,
            item_map,
            bound_cards,
            bound_pictures,
            texture_cache,
            marked_ids,
            favorite_ids,
        }
    }

    fn ensure_loaded_up_to(&self, target_loaded: usize) {
        let total = self.items.borrow().len();
        let desired = target_loaded.min(total);
        let current = self.store.n_items() as usize;
        if desired > current {
            let extra: Vec<gtk::StringObject> = (current..desired)
                .map(|i| gtk::StringObject::new(&i.to_string()))
                .collect();
            self.store.splice(current as u32, 0, &extra);
        }
    }

    pub fn set_items(&self, new_items: Vec<HistoryItem>, select_id: Option<&str>) {
        self.worker.bump_generation();

        {
            let mut map = self.item_map.borrow_mut();
            map.clear();
            for item in &new_items {
                map.insert(item.id.clone(), item.clone());
            }
            *self.items.borrow_mut() = new_items;
        }
        self.bound_pictures.borrow_mut().clear();

        let total = self.items.borrow().len();
        if total == 0 {
            let current = self.store.n_items();
            if current > 0 {
                self.store.splice(0, current, &[] as &[gtk::StringObject]);
            }
            self.selection.set_selected(gtk::INVALID_LIST_POSITION);
            return;
        }

        let target_idx = select_id
            .and_then(|id| self.items.borrow().iter().position(|item| item.id == id))
            .unwrap_or(0);

        let desired_loaded = ((target_idx + 16).max(INITIAL_PAGE)).min(total);
        let old_loaded = self.store.n_items() as usize;
        let rebind_limit = old_loaded.min(desired_loaded);

        if desired_loaded > old_loaded {
            let extra: Vec<gtk::StringObject> = (old_loaded..desired_loaded)
                .map(|i| gtk::StringObject::new(&i.to_string()))
                .collect();
            self.store.splice(old_loaded as u32, 0, &extra);
        } else if desired_loaded < old_loaded {
            self.store.splice(
                desired_loaded as u32,
                (old_loaded - desired_loaded) as u32,
                &[] as &[gtk::StringObject],
            );
        }

        let mut to_rebind: Vec<(usize, BoundCard)> = self
            .bound_cards
            .borrow()
            .iter()
            .filter(|&(&slot_idx, _)| slot_idx < rebind_limit)
            .map(|(&slot_idx, bound)| (slot_idx, bound.clone()))
            .collect();
        to_rebind.sort_unstable_by_key(|(slot_idx, _)| *slot_idx);

        let ctx = CardBindCtx {
            bound_pictures: Rc::clone(&self.bound_pictures),
            texture_cache: Rc::clone(&self.texture_cache),
            marked_ids: Rc::clone(&self.marked_ids),
            favorite_ids: Rc::clone(&self.favorite_ids),
            worker: Rc::clone(&self.worker),
        };
        for (slot_idx, bound) in to_rebind {
            let item = self.items.borrow().get(slot_idx).cloned();
            if let Some(item) = item {
                bind_card_to_item(&bound, slot_idx, &item, &ctx);
            }
        }

        if target_idx == 0 {
            self.container.vadjustment().set_value(0.0);
        }
        self.select_index(target_idx);
    }

    pub fn refresh_card_indicators(&self, item_id: Option<&str>) {
        let cards: Vec<BoundCard> = self.bound_cards.borrow().values().cloned().collect();
        for bound in cards {
            let wid = bound.root.widget_name().to_string();
            if wid.is_empty() {
                continue;
            }
            if let Some(target) = item_id
                && wid != target
            {
                continue;
            }
            update_card_indicators(&bound, &wid, &self.marked_ids, &self.favorite_ids);
        }
    }

    pub fn invalidate_texture(&self, item_id: &str) {
        self.texture_cache.borrow_mut().pop(item_id);
    }

    pub fn on_thumb_pixels(&self, item_id: &str, width: u32, height: u32, rgba: Vec<u8>) {
        if width == 0 || height == 0 {
            return;
        }
        let gbytes = glib::Bytes::from_owned(rgba);
        let tex: gdk::Texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &gbytes,
            (width as usize) * 4,
        )
        .upcast();
        self.texture_cache
            .borrow_mut()
            .put(item_id.to_string(), tex.clone());

        if let Some(pics) = self.bound_pictures.borrow().get(item_id) {
            for pic in pics {
                // Recycled-widget race guard: only paint if still bound to this item_id
                if pic.widget_name() == item_id {
                    pic.set_paintable(Some(&tex));
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }

    pub fn selected_index(&self) -> usize {
        let pos = self.selection.selected();
        if pos == gtk::INVALID_LIST_POSITION {
            0
        } else {
            (pos as usize).min(self.len().saturating_sub(1))
        }
    }

    pub fn selected_item(&self) -> Option<HistoryItem> {
        let pos = self.selection.selected();
        if pos == gtk::INVALID_LIST_POSITION {
            return None;
        }
        self.items.borrow().get(pos as usize).cloned()
    }

    pub fn select_index(&self, idx: usize) {
        let len = self.len();
        if len == 0 {
            self.selection.set_selected(gtk::INVALID_LIST_POSITION);
            return;
        }
        let clamped = idx.min(len - 1);
        let loaded = self.store.n_items() as usize;
        if clamped + 12 >= loaded && loaded < len {
            self.ensure_loaded_up_to(clamped + PAGE_STEP);
        }
        let pos = clamped as u32;
        self.worker.set_anchor(clamped);
        self.selection.set_selected(pos);
        self.grid
            .scroll_to(pos, gtk::ListScrollFlags::NONE, None);
    }

    pub fn visible_columns(&self) -> usize {
        let mut child = self.grid.first_child();
        let mut row_y: Option<f32> = None;
        let mut count = 0usize;

        while let Some(widget) = child {
            if widget.is_visible()
                && let Some(bounds) = widget.compute_bounds(&self.grid)
            {
                let y = bounds.y();
                match row_y {
                    None => {
                        row_y = Some(y);
                        count = 1;
                    }
                    Some(first_y) if (y - first_y).abs() < 6.0 => {
                        count += 1;
                    }
                    Some(_) => break,
                }
            }
            child = widget.next_sibling();
        }

        if count > 0 {
            count
        } else {
            ((self.grid.width().max(220)) / 216).max(1) as usize
        }
    }

    pub fn visible_rows(&self) -> usize {
        ((self.container.height().max(200)) / 200).max(1) as usize
    }
}
