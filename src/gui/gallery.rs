use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use lru::LruCache;

use crate::cache::CacheManager;
use crate::gui::worker::ThumbWorker;
use crate::model::HistoryItem;

#[derive(Clone)]
struct BoundCard {
    root: gtk::Box,
    picture: gtk::Picture,
    badge: gtk::Label,
    title: gtk::Label,
    meta: gtk::Label,
}

struct PendingTail {
    generation: u64,
    items: Vec<gtk::StringObject>,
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
    bound_pictures: Rc<RefCell<HashMap<String, Vec<gtk::Picture>>>>,
    texture_cache: Rc<RefCell<LruCache<String, gdk::Texture>>>,
    splice_gen: Rc<Cell<u64>>,
    pending_tail: Rc<RefCell<Option<PendingTail>>>,
}

impl GalleryView {
    pub fn new(
        cache: CacheManager,
        worker: Rc<ThumbWorker>,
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
                footer_top.append(&badge);
                footer_top.append(&title);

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
                            root: card.clone(),
                            picture,
                            badge,
                            title,
                            meta,
                        },
                    );
                }

                list_item.set_child(Some(&card));
            }
        });

        factory.connect_bind({
            let item_map = Rc::clone(&item_map);
            let bound_pictures = Rc::clone(&bound_pictures);
            let texture_cache = Rc::clone(&texture_cache);
            let worker = Rc::clone(&worker);
            move |_factory, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(str_obj) = list_item.item().and_downcast::<gtk::StringObject>() else {
                    return;
                };
                let id = str_obj.string().to_string();
                let Some(child) = list_item.child() else {
                    return;
                };
                let Some(bound) =
                    (unsafe { child.data::<BoundCard>("tack-bound").map(|p| p.as_ref().clone()) })
                else {
                    return;
                };

                let Some(item) = item_map.borrow().get(&id).cloned() else {
                    return;
                };

                bound.root.set_widget_name(&item.id);
                bound.picture.set_widget_name(&item.id);
                bound.title.set_text(&item.label);
                bound.meta.set_text(&item.summary_line());

                bound.badge.remove_css_class("badge-saved");
                bound.badge.remove_css_class("badge-clip");
                if item.is_saved() {
                    bound.badge.set_text("SAVED");
                    bound.badge.add_css_class("badge-saved");
                } else {
                    bound.badge.set_text("CLIP");
                    bound.badge.add_css_class("badge-clip");
                }

                bound_pictures
                    .borrow_mut()
                    .entry(item.id.clone())
                    .or_default()
                    .push(bound.picture.clone());

                if let Some(tex) = texture_cache.borrow_mut().get(&item.id).cloned() {
                    bound.picture.set_paintable(Some(&tex));
                } else {
                    bound.picture.set_paintable(gdk::Paintable::NONE);
                    worker.enqueue_thumb(list_item.position() as usize, item);
                }
            }
        });

        factory.connect_unbind({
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

        Self {
            container,
            grid,
            store,
            selection,
            worker,
            items,
            item_map,
            bound_pictures,
            texture_cache,
            splice_gen: Rc::new(Cell::new(0)),
            pending_tail: Rc::new(RefCell::new(None)),
        }
    }

    fn flush_pending_tail(&self, expected_gen: Option<u64>) {
        let mut slot = self.pending_tail.borrow_mut();
        let Some(pending) = slot.as_ref() else {
            return;
        };
        if let Some(req) = expected_gen
            && pending.generation != req
        {
            return;
        }
        if let Some(pending) = slot.take() {
            let pos = self.store.n_items();
            self.store.splice(pos, 0, &pending.items);
        }
    }

    pub fn set_items(&self, new_items: Vec<HistoryItem>, select_id: Option<&str>) {
        let next_gen = self.splice_gen.get().wrapping_add(1);
        self.splice_gen.set(next_gen);
        *self.pending_tail.borrow_mut() = None;

        {
            let mut map = self.item_map.borrow_mut();
            map.clear();
            for item in &new_items {
                map.insert(item.id.clone(), item.clone());
            }
            *self.items.borrow_mut() = new_items.clone();
        }
        self.bound_pictures.borrow_mut().clear();

        let ids: Vec<gtk::StringObject> = new_items
            .iter()
            .map(|item| gtk::StringObject::new(&item.id))
            .collect();

        if new_items.is_empty() {
            self.store.splice(0, self.store.n_items(), &ids);
            self.selection.set_selected(gtk::INVALID_LIST_POSITION);
            return;
        }

        let target_idx = select_id
            .and_then(|id| new_items.iter().position(|item| item.id == id))
            .unwrap_or(0);

        const INITIAL_STAGE: usize = 30;
        if ids.len() > 40 && target_idx < INITIAL_STAGE {
            let (head, tail) = ids.split_at(INITIAL_STAGE);
            self.store.splice(0, self.store.n_items(), head);
            *self.pending_tail.borrow_mut() = Some(PendingTail {
                generation: next_gen,
                items: tail.to_vec(),
            });
            self.select_index(target_idx);

            let this = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(60), move || {
                this.flush_pending_tail(Some(next_gen));
            });
        } else {
            self.store.splice(0, self.store.n_items(), &ids);
            self.select_index(target_idx);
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
        if idx >= self.store.n_items() as usize {
            self.flush_pending_tail(None);
        }
        let clamped = idx.min(len - 1) as u32;
        self.worker.set_anchor(clamped as usize);
        self.selection.set_selected(clamped);
        self.grid
            .scroll_to(clamped, gtk::ListScrollFlags::NONE, None);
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
