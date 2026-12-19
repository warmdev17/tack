use std::fs::File;
use std::os::fd::AsFd;

use anyhow::{Context, Result, anyhow, bail};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder};
use memmap2::MmapMut;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};

const FREEZE_NAMESPACE: &str = "tack-freeze";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Parse a slurp geometry string of the form `"x,y WxH"` (supporting negative coordinates).
pub fn parse_slurp_geometry(geom: &str) -> Result<LogicalRect> {
    let trimmed = geom.trim();
    let mut parts = trimmed.split_whitespace();
    let pos = parts
        .next()
        .ok_or_else(|| anyhow!("empty slurp geometry string"))?;
    let size = parts
        .next()
        .ok_or_else(|| anyhow!("missing size component in slurp geometry `{trimmed}`"))?;
    if parts.next().is_some() {
        bail!("unexpected trailing tokens in slurp geometry `{trimmed}`");
    }

    let (x_str, y_str) = pos
        .split_once(',')
        .ok_or_else(|| anyhow!("invalid position `{pos}` in slurp geometry `{trimmed}`"))?;
    let (w_str, h_str) = size
        .split_once('x')
        .ok_or_else(|| anyhow!("invalid size `{size}` in slurp geometry `{trimmed}`"))?;

    let x: i32 = x_str
        .parse()
        .with_context(|| format!("invalid x coordinate `{x_str}`"))?;
    let y: i32 = y_str
        .parse()
        .with_context(|| format!("invalid y coordinate `{y_str}`"))?;
    let width: u32 = w_str
        .parse()
        .with_context(|| format!("invalid width `{w_str}`"))?;
    let height: u32 = h_str
        .parse()
        .with_context(|| format!("invalid height `{h_str}`"))?;

    if width == 0 || height == 0 {
        bail!("slurp geometry dimensions must be > 0 (got {width}x{height})");
    }

    Ok(LogicalRect {
        x,
        y,
        width,
        height,
    })
}

#[derive(Debug, Clone, Copy)]
struct BufferCandidate {
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

struct OutputState {
    wl_output: wl_output::WlOutput,
    xdg_output: Option<zxdg_output_v1::ZxdgOutputV1>,

    // Raw wl_output metadata
    geo_x: i32,
    geo_y: i32,
    mode_w: u32,
    mode_h: u32,
    scale: i32,
    transform: wl_output::Transform,

    // xdg_output logical metadata (preferred when present)
    logical_pos: Option<(i32, i32)>,
    logical_size: Option<(u32, u32)>,

    // Screencopy state
    frame: Option<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1>,
    candidates: Vec<BufferCandidate>,
    chosen: Option<BufferCandidate>,
    copy_requested: bool,
    y_invert: bool,
    ready: bool,
    failed: bool,

    // Backing shm memory (kept alive until wl_buffer & wl_shm_pool are destroyed)
    _file: Option<File>,
    mmap: Option<MmapMut>,
    shm_pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,

    // Layer-shell overlay state
    surface: Option<wl_surface::WlSurface>,
    viewport: Option<wp_viewport::WpViewport>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    configured: bool,
    configure_serial: u32,
    closed: bool,
}

impl OutputState {
    fn new(wl_output: wl_output::WlOutput) -> Self {
        Self {
            wl_output,
            xdg_output: None,
            geo_x: 0,
            geo_y: 0,
            mode_w: 0,
            mode_h: 0,
            scale: 1,
            transform: wl_output::Transform::Normal,
            logical_pos: None,
            logical_size: None,
            frame: None,
            candidates: Vec::new(),
            chosen: None,
            copy_requested: false,
            y_invert: false,
            ready: false,
            failed: false,
            _file: None,
            mmap: None,
            shm_pool: None,
            buffer: None,
            surface: None,
            viewport: None,
            layer_surface: None,
            configured: false,
            configure_serial: 0,
            closed: false,
        }
    }

    fn effective_logical_rect(&self) -> LogicalRect {
        let (x, y) = self.logical_pos.unwrap_or((self.geo_x, self.geo_y));
        let (w, h) = self.logical_size.unwrap_or_else(|| {
            let s = self.scale.max(1) as u32;
            let (mw, mh) = if is_quarter_turn(self.transform) {
                (self.mode_h, self.mode_w)
            } else {
                (self.mode_w, self.mode_h)
            };
            ((mw / s).max(1), (mh / s).max(1))
        });
        LogicalRect {
            x,
            y,
            width: w.max(1),
            height: h.max(1),
        }
    }

    /// Determine the `wl_output::Transform` to apply to the captured buffer.
    /// Some compositors already deliver rotated pixels; detect that by aspect ratio mismatch
    /// when a 90/270-degree transform is active.
    fn effective_buffer_transform(&self, buf_w: u32, buf_h: u32) -> wl_output::Transform {
        if is_quarter_turn(self.transform) {
            let logical = self.effective_logical_rect();
            let buf_landscape = buf_w > buf_h;
            let log_landscape = logical.width > logical.height;
            if buf_w != buf_h && logical.width != logical.height && buf_landscape == log_landscape {
                return wl_output::Transform::Normal;
            }
        }
        self.transform
    }
}

struct FreezeState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    screencopy: Option<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1>,
    xdg_output_mgr: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    outputs: Vec<OutputState>,
}

impl FreezeState {
    fn new() -> Self {
        Self {
            compositor: None,
            shm: None,
            layer_shell: None,
            screencopy: None,
            xdg_output_mgr: None,
            viewporter: None,
            outputs: Vec::new(),
        }
    }

    fn allocate_and_copy(&mut self, output_idx: usize, candidate: BufferCandidate, qh: &QueueHandle<Self>) {
        let Some(shm) = self.shm.as_ref() else {
            if let Some(out) = self.outputs.get_mut(output_idx) {
                out.failed = true;
            }
            return;
        };
        let Some(out) = self.outputs.get_mut(output_idx) else {
            return;
        };
        if out.copy_requested || out.failed {
            return;
        }
        let Some(frame) = out.frame.as_ref() else {
            out.failed = true;
            return;
        };

        let Some(byte_len) = (candidate.stride as usize).checked_mul(candidate.height as usize) else {
            out.failed = true;
            return;
        };
        if byte_len == 0 || byte_len > i32::MAX as usize {
            out.failed = true;
            return;
        }

        let file = match tempfile::tempfile_in("/dev/shm").or_else(|_| tempfile::tempfile()) {
            Ok(f) => f,
            Err(_) => {
                out.failed = true;
                return;
            }
        };
        if file.set_len(byte_len as u64).is_err() {
            out.failed = true;
            return;
        }
        let mmap = match unsafe { MmapMut::map_mut(&file) } {
            Ok(m) => m,
            Err(_) => {
                out.failed = true;
                return;
            }
        };

        let pool = shm.create_pool(file.as_fd(), byte_len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            candidate.width as i32,
            candidate.height as i32,
            candidate.stride as i32,
            candidate.format,
            qh,
            (),
        );

        frame.copy(&buffer);
        out.chosen = Some(candidate);
        out.copy_requested = true;
        out._file = Some(file);
        out.mmap = Some(mmap);
        out.shm_pool = Some(pool);
        out.buffer = Some(buffer);
    }
}

delegate_noop!(FreezeState: wl_compositor::WlCompositor);
delegate_noop!(FreezeState: ignore wl_shm::WlShm);
delegate_noop!(FreezeState: wl_shm_pool::WlShmPool);
delegate_noop!(FreezeState: ignore wl_buffer::WlBuffer);
delegate_noop!(FreezeState: wl_region::WlRegion);
delegate_noop!(FreezeState: ignore wl_surface::WlSurface);
delegate_noop!(FreezeState: wp_viewporter::WpViewporter);
delegate_noop!(FreezeState: wp_viewport::WpViewport);
delegate_noop!(FreezeState: zxdg_output_manager_v1::ZxdgOutputManagerV1);
delegate_noop!(FreezeState: zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(FreezeState: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);

impl Dispatch<wl_registry::WlRegistry, ()> for FreezeState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor =
                        Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                            name,
                            version.min(6),
                            qh,
                            (),
                        ));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(
                        name,
                        version.min(2),
                        qh,
                        (),
                    ));
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell =
                        Some(registry.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(
                            name,
                            version.min(4),
                            qh,
                            (),
                        ));
                }
                "zwlr_screencopy_manager_v1" => {
                    state.screencopy = Some(
                        registry.bind::<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ),
                    );
                }
                "zxdg_output_manager_v1" => {
                    state.xdg_output_mgr =
                        Some(registry.bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ));
                }
                "wp_viewporter" => {
                    state.viewporter =
                        Some(registry.bind::<wp_viewporter::WpViewporter, _, _>(
                            name,
                            version.min(1),
                            qh,
                            (),
                        ));
                }
                "wl_output" => {
                    let idx = state.outputs.len();
                    let out = registry.bind::<wl_output::WlOutput, _, _>(
                        name,
                        version.min(4),
                        qh,
                        idx,
                    );
                    state.outputs.push(OutputState::new(out));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for FreezeState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = state.outputs.get_mut(*idx) else {
            return;
        };
        match event {
            wl_output::Event::Geometry {
                x, y, transform, ..
            } => {
                out.geo_x = x;
                out.geo_y = y;
                if let WEnum::Value(t) = transform {
                    out.transform = t;
                }
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                if matches!(flags, WEnum::Value(f) if f.contains(wl_output::Mode::Current))
                    && width > 0
                    && height > 0
                {
                    out.mode_w = width as u32;
                    out.mode_h = height as u32;
                }
            }
            wl_output::Event::Scale { factor } if factor > 0 => {
                out.scale = factor;
            }
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, usize> for FreezeState {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = state.outputs.get_mut(*idx) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                out.logical_pos = Some((x, y));
            }
            zxdg_output_v1::Event::LogicalSize { width, height } if width > 0 && height > 0 => {
                out.logical_size = Some((width as u32, height as u32));
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, usize> for FreezeState {
    fn event(
        state: &mut Self,
        frame: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        idx: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let WEnum::Value(fmt) = format else {
                    return;
                };
                if format_priority(fmt).is_none() || width == 0 || height == 0 || stride == 0 {
                    return;
                }
                let candidate = BufferCandidate {
                    format: fmt,
                    width,
                    height,
                    stride,
                };
                if frame.version() < 3 {
                    state.allocate_and_copy(*idx, candidate, qh);
                } else if let Some(out) = state.outputs.get_mut(*idx) {
                    out.candidates.push(candidate);
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                let best = state.outputs.get(*idx).and_then(|out| {
                    out.candidates
                        .iter()
                        .copied()
                        .min_by_key(|c| format_priority(c.format).unwrap_or(u8::MAX))
                });
                if let Some(candidate) = best {
                    state.allocate_and_copy(*idx, candidate, qh);
                } else if let Some(out) = state.outputs.get_mut(*idx) {
                    out.failed = true;
                }
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags } => {
                if let Some(out) = state.outputs.get_mut(*idx)
                    && matches!(flags, WEnum::Value(f) if f.contains(zwlr_screencopy_frame_v1::Flags::YInvert))
                {
                    out.y_invert = true;
                }
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                if let Some(out) = state.outputs.get_mut(*idx) {
                    out.ready = true;
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                if let Some(out) = state.outputs.get_mut(*idx) {
                    out.failed = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for FreezeState {
    fn event(
        state: &mut Self,
        _: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = state.outputs.get_mut(*idx) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                out.configured = true;
                out.configure_serial = serial;
            }
            zwlr_layer_surface_v1::Event::Closed => {
                out.closed = true;
            }
            _ => {}
        }
    }
}

pub struct FreezeSession {
    event_queue: EventQueue<FreezeState>,
    state: FreezeState,
    unfrozen: bool,
}

impl FreezeSession {
    /// Capture every Wayland output into shared memory and map a passive `Layer::Overlay`
    /// surface (`"tack-freeze"`) over each output so `slurp` can select over a frozen frame.
    pub fn start(include_pointer: bool) -> Result<Self> {
        let conn = Connection::connect_to_env()
            .context("failed connecting to Wayland display for screen freeze")?;
        let mut event_queue = conn.new_event_queue::<FreezeState>();
        let qh = event_queue.handle();
        let display = conn.display();

        let mut state = FreezeState::new();
        let _registry = display.get_registry(&qh, ());
        event_queue
            .roundtrip(&mut state)
            .context("Wayland registry roundtrip failed")?;

        let compositor = state
            .compositor
            .clone()
            .ok_or_else(|| anyhow!("compositor does not expose wl_compositor"))?;
        if state.shm.is_none() {
            bail!("compositor does not expose wl_shm");
        }
        let layer_shell = state
            .layer_shell
            .clone()
            .ok_or_else(|| anyhow!("compositor does not expose zwlr_layer_shell_v1"))?;
        let screencopy = state
            .screencopy
            .clone()
            .ok_or_else(|| anyhow!("compositor does not expose zwlr_screencopy_manager_v1"))?;
        if state.outputs.is_empty() {
            bail!("no Wayland outputs discovered");
        }

        let mut session = Self {
            event_queue,
            state,
            unfrozen: false,
        };

        // Gather logical output positions/sizes if xdg_output_manager_v1 is available.
        if let Some(xdg_mgr) = session.state.xdg_output_mgr.clone() {
            for (idx, out) in session.state.outputs.iter_mut().enumerate() {
                out.xdg_output = Some(xdg_mgr.get_xdg_output(&out.wl_output, &qh, idx));
            }
            session
                .event_queue
                .roundtrip(&mut session.state)
                .context("xdg_output roundtrip failed")?;
        }

        // Start screencopy on every output simultaneously.
        let overlay_cursor = i32::from(include_pointer);
        for (idx, out) in session.state.outputs.iter_mut().enumerate() {
            let frame = screencopy.capture_output(overlay_cursor, &out.wl_output, &qh, idx);
            out.frame = Some(frame);
        }

        while session.state.outputs.iter().any(|o| !o.ready && !o.failed) {
            session
                .event_queue
                .blocking_dispatch(&mut session.state)
                .context("failed dispatching screencopy events")?;
        }

        // Clean up screencopy frame objects immediately.
        for out in &mut session.state.outputs {
            if let Some(frame) = out.frame.take() {
                frame.destroy();
            }
        }

        for (idx, out) in session.state.outputs.iter_mut().enumerate() {
            if out.failed {
                bail!("screencopy failed for output #{idx}");
            }
            let Some(chosen) = out.chosen else {
                bail!("no supported shm buffer format offered for output #{idx}");
            };
            if out.mmap.is_none() || out.buffer.is_none() {
                bail!("missing shm buffer allocation for output #{idx}");
            }
            if out.y_invert
                && let Some(mmap) = out.mmap.as_mut()
            {
                flip_rows_in_place(mmap, chosen.height as usize, chosen.stride as usize);
                out.y_invert = false;
            }
        }

        // Map one passive Layer::Overlay surface per output with an empty input region so
        // slurp (mapped afterward on Layer::Overlay) renders above and owns all input.
        let empty_region = compositor.create_region(&qh, ());
        for (idx, out) in session.state.outputs.iter_mut().enumerate() {
            let surface = compositor.create_surface(&qh, ());
            surface.set_input_region(Some(&empty_region));

            let layer_surface = layer_shell.get_layer_surface(
                &surface,
                Some(&out.wl_output),
                zwlr_layer_shell_v1::Layer::Overlay,
                FREEZE_NAMESPACE.to_string(),
                &qh,
                idx,
            );
            layer_surface.set_anchor(
                zwlr_layer_surface_v1::Anchor::Top
                    | zwlr_layer_surface_v1::Anchor::Bottom
                    | zwlr_layer_surface_v1::Anchor::Left
                    | zwlr_layer_surface_v1::Anchor::Right,
            );
            layer_surface.set_exclusive_zone(-1);
            layer_surface.set_keyboard_interactivity(
                zwlr_layer_surface_v1::KeyboardInteractivity::None,
            );
            layer_surface.set_size(0, 0);
            surface.commit();

            out.surface = Some(surface);
            out.layer_surface = Some(layer_surface);
        }
        empty_region.destroy();

        while session
            .state
            .outputs
            .iter()
            .any(|o| !o.configured && !o.closed)
        {
            session
                .event_queue
                .blocking_dispatch(&mut session.state)
                .context("failed waiting for layer surface configure")?;
        }

        let viewporter = session.state.viewporter.clone();
        for (idx, out) in session.state.outputs.iter_mut().enumerate() {
            if out.closed {
                bail!("freeze layer surface closed prematurely for output #{idx}");
            }
            let chosen = out.chosen.expect("validated chosen buffer above");
            let logical = out.effective_logical_rect();
            let eff_transform = out.effective_buffer_transform(chosen.width, chosen.height);
            let surface = out.surface.as_ref().expect("created surface above");
            let layer_surface = out
                .layer_surface
                .as_ref()
                .expect("created layer surface above");
            let buffer = out.buffer.as_ref().expect("validated buffer above");

            layer_surface.ack_configure(out.configure_serial);
            if eff_transform != wl_output::Transform::Normal {
                surface.set_buffer_transform(eff_transform);
            }
            if let Some(vp_mgr) = viewporter.as_ref() {
                let vp = vp_mgr.get_viewport(surface, &qh, ());
                vp.set_destination(logical.width as i32, logical.height as i32);
                out.viewport = Some(vp);
            } else {
                surface.set_buffer_scale(out.scale.max(1));
            }
            surface.attach(Some(buffer), 0, 0);
            surface.damage_buffer(0, 0, chosen.width as i32, chosen.height as i32);
            surface.commit();
        }

        // Ensure the compositor finishes mapping all tack-freeze overlay surfaces before slurp starts.
        session
            .event_queue
            .roundtrip(&mut session.state)
            .context("final freeze surface map roundtrip failed")?;

        Ok(session)
    }

    /// Crop `rect` directly from the frozen in-memory buffers, immediately unfreeze the display,
    /// and encode the cropped RGBA pixels as a lossless PNG.
    pub fn crop_to_png_and_unfreeze(mut self, rect: LogicalRect) -> Result<Vec<u8>> {
        let crop_res = {
            let views: Vec<CapturedOutputView<'_>> = self
                .state
                .outputs
                .iter()
                .filter_map(|out| {
                    let chosen = out.chosen?;
                    let mmap = out.mmap.as_ref()?;
                    let logical = out.effective_logical_rect();
                    let eff_transform = out.effective_buffer_transform(chosen.width, chosen.height);
                    Some(CapturedOutputView {
                        logical_x: logical.x,
                        logical_y: logical.y,
                        logical_w: logical.width,
                        logical_h: logical.height,
                        buf_w: chosen.width,
                        buf_h: chosen.height,
                        stride: chosen.stride,
                        format: chosen.format,
                        transform: eff_transform,
                        data: mmap.as_ref(),
                    })
                })
                .collect();
            crop_outputs_to_rgba(&views, rect)
        };

        // Unfreeze immediately before the PNG encoding step so the desktop feels instant.
        self.cleanup();

        let (width, height, rgba) = crop_res?;
        encode_rgba_png(width, height, &rgba)
    }

    pub fn unfreeze(mut self) {
        self.cleanup();
    }

    fn cleanup(&mut self) {
        if self.unfrozen {
            return;
        }
        self.unfrozen = true;

        // 1. Destroy overlay surfaces first so the compositor releases buffer references.
        for out in &mut self.state.outputs {
            if let Some(frame) = out.frame.take() {
                frame.destroy();
            }
            if let Some(ls) = out.layer_surface.take() {
                ls.destroy();
            }
            if let Some(vp) = out.viewport.take() {
                vp.destroy();
            }
            if let Some(surface) = out.surface.take() {
                surface.destroy();
            }
            if let Some(xdg_out) = out.xdg_output.take() {
                xdg_out.destroy();
            }
        }
        let _ = self.event_queue.roundtrip(&mut self.state);

        // 2. Destroy shm buffers & pools, then wait for compositor acknowledgement.
        for out in &mut self.state.outputs {
            if let Some(buf) = out.buffer.take() {
                buf.destroy();
            }
            if let Some(pool) = out.shm_pool.take() {
                pool.destroy();
            }
        }
        let _ = self.event_queue.roundtrip(&mut self.state);

        // 3. Only now drop the backing mmaps & temp files.
        for out in &mut self.state.outputs {
            out.mmap.take();
            out._file.take();
        }
    }
}

impl Drop for FreezeSession {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn is_quarter_turn(t: wl_output::Transform) -> bool {
    matches!(
        t,
        wl_output::Transform::_90
            | wl_output::Transform::_270
            | wl_output::Transform::Flipped90
            | wl_output::Transform::Flipped270
    )
}

fn format_priority(format: wl_shm::Format) -> Option<u8> {
    match format {
        wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => Some(0),
        wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888 => Some(1),
        wl_shm::Format::Xrgb2101010 | wl_shm::Format::Argb2101010 => Some(2),
        wl_shm::Format::Xbgr2101010 | wl_shm::Format::Abgr2101010 => Some(3),
        wl_shm::Format::Rgb888 | wl_shm::Format::Bgr888 => Some(4),
        _ => None,
    }
}

fn bytes_per_pixel(format: wl_shm::Format) -> Option<usize> {
    match format {
        wl_shm::Format::Xrgb8888
        | wl_shm::Format::Argb8888
        | wl_shm::Format::Xbgr8888
        | wl_shm::Format::Abgr8888
        | wl_shm::Format::Xrgb2101010
        | wl_shm::Format::Argb2101010
        | wl_shm::Format::Xbgr2101010
        | wl_shm::Format::Abgr2101010 => Some(4),
        wl_shm::Format::Rgb888 | wl_shm::Format::Bgr888 => Some(3),
        _ => None,
    }
}

fn flip_rows_in_place(data: &mut [u8], height: usize, stride: usize) {
    if height < 2 || stride == 0 {
        return;
    }
    let mut row_tmp = vec![0u8; stride];
    for top in 0..(height / 2) {
        let bottom = height - 1 - top;
        let top_start = top * stride;
        let bot_start = bottom * stride;
        if bot_start + stride > data.len() {
            break;
        }
        row_tmp.copy_from_slice(&data[top_start..top_start + stride]);
        data.copy_within(bot_start..bot_start + stride, top_start);
        data[bot_start..bot_start + stride].copy_from_slice(&row_tmp);
    }
}

#[derive(Clone, Copy)]
struct CapturedOutputView<'a> {
    logical_x: i32,
    logical_y: i32,
    logical_w: u32,
    logical_h: u32,
    buf_w: u32,
    buf_h: u32,
    stride: u32,
    format: wl_shm::Format,
    transform: wl_output::Transform,
    data: &'a [u8],
}

impl<'a> CapturedOutputView<'a> {
    fn upright_dims(&self) -> (u32, u32) {
        if is_quarter_turn(self.transform) {
            (self.buf_h, self.buf_w)
        } else {
            (self.buf_w, self.buf_h)
        }
    }

    fn effective_scale(&self) -> f64 {
        let (uw, uh) = self.upright_dims();
        let sx = uw as f64 / self.logical_w.max(1) as f64;
        let sy = uh as f64 / self.logical_h.max(1) as f64;
        sx.max(sy).max(1.0)
    }

    fn intersects(&self, rect: LogicalRect) -> bool {
        let rx0 = rect.x as i64;
        let ry0 = rect.y as i64;
        let rx1 = rx0 + rect.width as i64;
        let ry1 = ry0 + rect.height as i64;
        let ox0 = self.logical_x as i64;
        let oy0 = self.logical_y as i64;
        let ox1 = ox0 + self.logical_w as i64;
        let oy1 = oy0 + self.logical_h as i64;
        rx0 < ox1 && rx1 > ox0 && ry0 < oy1 && ry1 > oy0
    }
}

fn decode_pixel_rgba(format: wl_shm::Format, px: &[u8]) -> [u8; 4] {
    match format {
        // Little-endian XRGB/ARGB is stored as [B, G, R, X/A].
        wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => [px[2], px[1], px[0], 255],
        // Little-endian XBGR/ABGR is stored as [R, G, B, X/A].
        wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888 => [px[0], px[1], px[2], 255],
        // 10-bit packed little-endian u32.
        wl_shm::Format::Xrgb2101010 | wl_shm::Format::Argb2101010 => {
            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            let r = ((v >> 20) & 0x3ff) >> 2;
            let g = ((v >> 10) & 0x3ff) >> 2;
            let b = (v & 0x3ff) >> 2;
            [r as u8, g as u8, b as u8, 255]
        }
        wl_shm::Format::Xbgr2101010 | wl_shm::Format::Abgr2101010 => {
            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            let r = (v & 0x3ff) >> 2;
            let g = ((v >> 10) & 0x3ff) >> 2;
            let b = ((v >> 20) & 0x3ff) >> 2;
            [r as u8, g as u8, b as u8, 255]
        }
        // Wayland DRM 24-bit formats in little-endian byte order.
        wl_shm::Format::Rgb888 => [px[2], px[1], px[0], 255],
        wl_shm::Format::Bgr888 => [px[0], px[1], px[2], 255],
        _ => [0, 0, 0, 255],
    }
}

/// Map upright output pixel `(ux, uy)` back into raw buffer coordinates `(bx, by)`.
fn map_upright_to_buffer(
    ux: u32,
    uy: u32,
    bw: u32,
    bh: u32,
    transform: wl_output::Transform,
) -> (u32, u32) {
    if bw == 0 || bh == 0 {
        return (0, 0);
    }
    let (bx, by) = match transform {
        wl_output::Transform::Normal => (ux, uy),
        wl_output::Transform::_90 => (bw.saturating_sub(1).saturating_sub(uy), ux),
        wl_output::Transform::_180 => (
            bw.saturating_sub(1).saturating_sub(ux),
            bh.saturating_sub(1).saturating_sub(uy),
        ),
        wl_output::Transform::_270 => (uy, bh.saturating_sub(1).saturating_sub(ux)),
        wl_output::Transform::Flipped => (bw.saturating_sub(1).saturating_sub(ux), uy),
        wl_output::Transform::Flipped90 => (uy, ux),
        wl_output::Transform::Flipped180 => (ux, bh.saturating_sub(1).saturating_sub(uy)),
        wl_output::Transform::Flipped270 => (
            bw.saturating_sub(1).saturating_sub(uy),
            bh.saturating_sub(1).saturating_sub(ux),
        ),
        _ => (ux, uy),
    };
    (bx.min(bw - 1), by.min(bh - 1))
}

fn crop_outputs_to_rgba(
    outputs: &[CapturedOutputView<'_>],
    rect: LogicalRect,
) -> Result<(u32, u32, Vec<u8>)> {
    if rect.width == 0 || rect.height == 0 {
        bail!("crop rect dimensions must be > 0");
    }

    let intersecting: Vec<&CapturedOutputView<'_>> =
        outputs.iter().filter(|o| o.intersects(rect)).collect();
    if intersecting.is_empty() {
        bail!(
            "selected region {},{} {}x{} does not intersect any captured output",
            rect.x,
            rect.y,
            rect.width,
            rect.height
        );
    }

    let rx0 = rect.x as i64;
    let ry0 = rect.y as i64;
    let rx1 = rx0 + rect.width as i64;
    let ry1 = ry0 + rect.height as i64;

    // Fast 1:1 path: single unscaled, unrotated output fully covers the crop rect.
    if intersecting.len() == 1 {
        let out = intersecting[0];
        let ox0 = out.logical_x as i64;
        let oy0 = out.logical_y as i64;
        let ox1 = ox0 + out.logical_w as i64;
        let oy1 = oy0 + out.logical_h as i64;
        if out.transform == wl_output::Transform::Normal
            && out.buf_w == out.logical_w
            && out.buf_h == out.logical_h
            && rx0 >= ox0
            && ry0 >= oy0
            && rx1 <= ox1
            && ry1 <= oy1
            && let Some(bpp) = bytes_per_pixel(out.format)
        {
            let w = rect.width as usize;
            let h = rect.height as usize;
            let start_x = (rx0 - ox0) as usize;
            let start_y = (ry0 - oy0) as usize;
            let stride = out.stride as usize;
            let mut rgba = vec![0u8; w * h * 4];
            for row in 0..h {
                let src_row_off = (start_y + row) * stride + start_x * bpp;
                let dst_row_off = row * w * 4;
                if src_row_off + w * bpp > out.data.len() {
                    bail!("frozen output buffer truncated during fast crop");
                }
                for col in 0..w {
                    let s = src_row_off + col * bpp;
                    let d = dst_row_off + col * 4;
                    rgba[d..d + 4].copy_from_slice(&decode_pixel_rgba(out.format, &out.data[s..s + bpp]));
                }
            }
            return Ok((rect.width, rect.height, rgba));
        }
    }

    // General path: fractional scaling, output rotation, and multi-monitor spanning.
    let out_scale = intersecting
        .iter()
        .map(|o| o.effective_scale())
        .fold(1.0_f64, f64::max);
    let dst_w = ((rect.width as f64 * out_scale).round() as u32).max(1);
    let dst_h = ((rect.height as f64 * out_scale).round() as u32).max(1);
    let mut rgba = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }

    for out in intersecting {
        let Some(bpp) = bytes_per_pixel(out.format) else {
            continue;
        };
        let (uw, uh) = out.upright_dims();
        if uw == 0 || uh == 0 {
            continue;
        }
        let ix0 = rx0.max(out.logical_x as i64);
        let iy0 = ry0.max(out.logical_y as i64);
        let ix1 = rx1.min(out.logical_x as i64 + out.logical_w as i64);
        let iy1 = ry1.min(out.logical_y as i64 + out.logical_h as i64);
        if ix0 >= ix1 || iy0 >= iy1 {
            continue;
        }

        let dx0 = (((ix0 - rx0) as f64 * out_scale).floor() as u32).min(dst_w);
        let dy0 = (((iy0 - ry0) as f64 * out_scale).floor() as u32).min(dst_h);
        let dx1 = (((ix1 - rx0) as f64 * out_scale).ceil() as u32).min(dst_w);
        let dy1 = (((iy1 - ry0) as f64 * out_scale).ceil() as u32).min(dst_h);

        let scale_x = uw as f64 / out.logical_w.max(1) as f64;
        let scale_y = uh as f64 / out.logical_h.max(1) as f64;
        let stride = out.stride as usize;

        for dy in dy0..dy1 {
            let log_y = rect.y as f64 + (dy as f64 + 0.5) / out_scale;
            let rel_y = log_y - out.logical_y as f64;
            if rel_y < 0.0 || rel_y >= out.logical_h as f64 {
                continue;
            }
            let uy = ((rel_y * scale_y).floor() as u32).min(uh - 1);
            let dst_row_off = (dy as usize) * (dst_w as usize) * 4;

            for dx in dx0..dx1 {
                let log_x = rect.x as f64 + (dx as f64 + 0.5) / out_scale;
                let rel_x = log_x - out.logical_x as f64;
                if rel_x < 0.0 || rel_x >= out.logical_w as f64 {
                    continue;
                }
                let ux = ((rel_x * scale_x).floor() as u32).min(uw - 1);
                let (bx, by) = map_upright_to_buffer(ux, uy, out.buf_w, out.buf_h, out.transform);
                let src_off = (by as usize) * stride + (bx as usize) * bpp;
                if src_off + bpp <= out.data.len() {
                    let d = dst_row_off + (dx as usize) * 4;
                    rgba[d..d + 4]
                        .copy_from_slice(&decode_pixel_rgba(out.format, &out.data[src_off..src_off + bpp]));
                }
            }
        }
    }

    Ok((dst_w, dst_h, rgba))
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut png_bytes = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, FilterType::Adaptive);
    encoder
        .write_image(rgba, width, height, ColorType::Rgba8.into())
        .context("failed encoding cropped screenshot to PNG")?;
    Ok(png_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn parse_slurp_geometry_handles_positive_negative_and_invalid() {
        assert_eq!(
            parse_slurp_geometry("10,20 300x200").unwrap(),
            LogicalRect {
                x: 10,
                y: 20,
                width: 300,
                height: 200,
            }
        );
        assert_eq!(
            parse_slurp_geometry("  -100,-50 1920x1080 \n").unwrap(),
            LogicalRect {
                x: -100,
                y: -50,
                width: 1920,
                height: 1080,
            }
        );
        assert!(parse_slurp_geometry("").is_err());
        assert!(parse_slurp_geometry("10,20").is_err());
        assert!(parse_slurp_geometry("10,20 0x100").is_err());
        assert!(parse_slurp_geometry("10,20 100x0").is_err());
        assert!(parse_slurp_geometry("10,20 100x200 extra").is_err());
        assert!(parse_slurp_geometry("10-20 100x200").is_err());
    }

    #[test]
    fn flip_rows_in_place_reverses_vertical_order() {
        let stride = 8; // 4px row + 4 padding bytes
        let mut buf = vec![
            1, 1, 1, 1, 9, 9, 9, 9, // row 0
            2, 2, 2, 2, 8, 8, 8, 8, // row 1
            3, 3, 3, 3, 7, 7, 7, 7, // row 2
        ];
        flip_rows_in_place(&mut buf, 3, stride);
        assert_eq!(&buf[0..8], &[3, 3, 3, 3, 7, 7, 7, 7]);
        assert_eq!(&buf[8..16], &[2, 2, 2, 2, 8, 8, 8, 8]);
        assert_eq!(&buf[16..24], &[1, 1, 1, 1, 9, 9, 9, 9]);
    }

    #[test]
    fn decode_pixel_rgba_handles_xrgb_xbgr_rgb_and_10bit() {
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Xrgb8888, &[0x11, 0x22, 0x33, 0x00]),
            [0x33, 0x22, 0x11, 255]
        );
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Argb8888, &[0x11, 0x22, 0x33, 0x44]),
            [0x33, 0x22, 0x11, 255]
        );
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Xbgr8888, &[0xaa, 0xbb, 0xcc, 0x00]),
            [0xaa, 0xbb, 0xcc, 255]
        );
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Rgb888, &[0x01, 0x02, 0x03]),
            [0x03, 0x02, 0x01, 255]
        );
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Bgr888, &[0x01, 0x02, 0x03]),
            [0x01, 0x02, 0x03, 255]
        );
        let packed_xrgb10 = (0x3ffu32 << 20) | (0x200u32 << 10) | 0x0ffu32;
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Xrgb2101010, &packed_xrgb10.to_le_bytes()),
            [255, 128, 63, 255]
        );
        let packed_xbgr10 = 0x3ffu32 | (0x200u32 << 10) | (0x0ffu32 << 20);
        assert_eq!(
            decode_pixel_rgba(wl_shm::Format::Xbgr2101010, &packed_xbgr10.to_le_bytes()),
            [255, 128, 63, 255]
        );
    }

    #[test]
    fn crop_outputs_to_rgba_fast_path_and_multi_output_and_scaled_and_rotated() {
        // Output 1: 4x2 XRGB8888 at (0,0), unscaled, normal. Top-left = red, others = green.
        let mut out1_buf = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let off = (y * 4 + x) * 4;
                if x < 2 && y == 0 {
                    out1_buf[off..off + 4].copy_from_slice(&[0, 0, 255, 0]); // red
                } else {
                    out1_buf[off..off + 4].copy_from_slice(&[0, 255, 0, 0]); // green
                }
            }
        }
        let view1 = CapturedOutputView {
            logical_x: 0,
            logical_y: 0,
            logical_w: 4,
            logical_h: 2,
            buf_w: 4,
            buf_h: 2,
            stride: 16,
            format: wl_shm::Format::Xrgb8888,
            transform: wl_output::Transform::Normal,
            data: &out1_buf,
        };

        // Fast 1:1 crop.
        let (w, h, rgba) = crop_outputs_to_rgba(
            &[view1],
            LogicalRect {
                x: 1,
                y: 0,
                width: 2,
                height: 2,
            },
        )
        .unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 255, 0, 255]);

        // Output 2: 2x4 XBGR8888 rotated 90 deg at logical (4,0) with logical size 2x1 (2x scale).
        // Make raw pixel (bx=0, by=0) blue and all others yellow.
        let mut out2_buf = vec![0u8; 2 * 4 * 4];
        for by in 0..4 {
            for bx in 0..2 {
                let off = (by * 2 + bx) * 4;
                if bx == 0 && by == 0 {
                    out2_buf[off..off + 4].copy_from_slice(&[0, 0, 255, 0]); // blue
                } else {
                    out2_buf[off..off + 4].copy_from_slice(&[255, 255, 0, 0]); // yellow
                }
            }
        }
        let view2 = CapturedOutputView {
            logical_x: 4,
            logical_y: 0,
            logical_w: 2,
            logical_h: 1,
            buf_w: 2,
            buf_h: 4,
            stride: 8,
            format: wl_shm::Format::Xbgr8888,
            transform: wl_output::Transform::_90,
            data: &out2_buf,
        };

        // Multi-output spanning crop across x=3..5, y=0..1; scale comes from view2 (2.0).
        let (mw, mh, mrgba) = crop_outputs_to_rgba(
            &[view1, view2],
            LogicalRect {
                x: 3,
                y: 0,
                width: 2,
                height: 1,
            },
        )
        .unwrap();
        assert_eq!((mw, mh), (4, 2));
        // Left half comes from view1 (green).
        assert_eq!(&mrgba[0..4], &[0, 255, 0, 255]);
        // Right half comes from view2: upright (0,0) -> (1,0) yellow, upright (0,1) -> (0,0) blue.
        assert_eq!(
            map_upright_to_buffer(0, 1, 2, 4, wl_output::Transform::_90),
            (0, 0)
        );
        assert_eq!(
            map_upright_to_buffer(3, 1, 2, 4, wl_output::Transform::_270),
            (1, 0)
        );
        assert_eq!(
            map_upright_to_buffer(0, 0, 2, 4, wl_output::Transform::Flipped270),
            (1, 3)
        );
        assert_eq!(&mrgba[8..12], &[255, 255, 0, 255]); // (dx=2, dy=0) -> upright (0,0) -> yellow
        assert_eq!(&mrgba[24..28], &[0, 0, 255, 255]); // (dx=2, dy=1) -> upright (0,1) -> blue
    }

    #[test]
    fn encode_rgba_png_produces_valid_decodable_png() {
        let mut rgba = Vec::with_capacity(4 * 3 * 4);
        for i in 0..(4 * 3) {
            rgba.extend_from_slice(&[(i * 20) as u8, 120, 240, 255]);
        }
        let png = encode_rgba_png(4, 3, &rgba).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (4, 3));
        assert_eq!(decoded.as_raw(), &rgba);
    }

    fn parse_ppm_p6_rgb(ppm: &[u8]) -> (usize, usize, &[u8]) {
        let mut idx = 0usize;
        let mut tokens = Vec::with_capacity(4);
        while tokens.len() < 4 {
            while idx < ppm.len() && ppm[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx < ppm.len() && ppm[idx] == b'#' {
                while idx < ppm.len() && ppm[idx] != b'\n' {
                    idx += 1;
                }
                continue;
            }
            let start = idx;
            while idx < ppm.len() && !ppm[idx].is_ascii_whitespace() {
                idx += 1;
            }
            tokens.push(std::str::from_utf8(&ppm[start..idx]).expect("valid ASCII PPM header"));
        }
        assert_eq!(tokens[0], "P6", "expected binary PPM P6");
        let w: usize = tokens[1].parse().expect("valid PPM width");
        let h: usize = tokens[2].parse().expect("valid PPM height");
        assert_eq!(tokens[3], "255", "expected PPM maxval 255");
        // Skip the single whitespace byte separating header from pixel payload.
        let data_start = idx + 1;
        (w, h, &ppm[data_start..data_start + w * h * 3])
    }

    #[test]
    #[ignore = "requires a live niri Wayland session with slurp and grim installed"]
    fn live_wayland_freeze_stacks_under_slurp_and_crops_cleanly() {
        let t0 = Instant::now();
        let session = FreezeSession::start(false).expect("FreezeSession::start failed");
        let start_ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!("FreezeSession::start elapsed: {start_ms:.2} ms");

        let layers_freeze_only = String::from_utf8_lossy(
            &Command::new("niri")
                .args(["msg", "layers"])
                .output()
                .expect("niri msg layers failed")
                .stdout,
        )
        .to_string();
        let freeze_only_overlay = layers_freeze_only
            .split("Overlay layer:")
            .nth(1)
            .expect("Overlay layer missing before slurp");
        let freeze_only_pos = freeze_only_overlay
            .find("Namespace: \"tack-freeze\"")
            .expect("tack-freeze not found on Overlay layer before slurp");
        let freeze_only_tail = &freeze_only_overlay[freeze_only_pos..];
        let freeze_only_block = freeze_only_tail
            .split("Surface:")
            .next()
            .unwrap_or(freeze_only_tail);
        assert!(
            freeze_only_block.contains("Keyboard interactivity: none"),
            "tack-freeze must have Keyboard interactivity: none: {freeze_only_block}"
        );

        let mut slurp = Command::new("slurp")
            .args(["-b", "#ff00ffff"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed spawning slurp");

        std::thread::sleep(Duration::from_millis(120));

        let layers_with_slurp = String::from_utf8_lossy(
            &Command::new("niri")
                .args(["msg", "layers"])
                .output()
                .expect("niri msg layers failed")
                .stdout,
        )
        .to_string();
        println!("--- niri msg layers (with slurp) ---\n{layers_with_slurp}");

        let grim_out = Command::new("grim")
            .args(["-g", "100,100 16x16", "-t", "ppm", "-"])
            .output()
            .expect("failed spawning grim for stacking probe");

        let _ = slurp.kill();
        let _ = slurp.wait();

        assert!(
            grim_out.status.success(),
            "grim stacking probe failed: {}",
            String::from_utf8_lossy(&grim_out.stderr)
        );
        let (pw, ph, prgb) = parse_ppm_p6_rgb(&grim_out.stdout);
        assert_eq!((pw, ph), (16, 16));
        let center_off = (8 * pw + 8) * 3;
        let sampled = [prgb[center_off], prgb[center_off + 1], prgb[center_off + 2]];
        println!("live composited center pixel (108,108) with slurp #ff00ffff: {sampled:?}");

        let overlay_section = layers_with_slurp
            .split("Overlay layer:")
            .nth(1)
            .expect("Overlay layer missing from niri msg layers");
        let freeze_pos = overlay_section
            .find("Namespace: \"tack-freeze\"")
            .expect("tack-freeze not found on Overlay layer");
        assert!(
            overlay_section.contains("Namespace: \"selection\""),
            "slurp selection not found on Overlay layer"
        );
        let freeze_tail = &overlay_section[freeze_pos..];
        let freeze_block = freeze_tail.split("Surface:").next().unwrap_or(freeze_tail);
        assert!(
            freeze_block.contains("Keyboard interactivity: none"),
            "tack-freeze must not steal keyboard interactivity: {freeze_block}"
        );
        assert!(
            sampled[0] >= 245 && sampled[1] <= 10 && sampled[2] >= 245,
            "expected slurp magenta overlay on top of tack-freeze, got RGB {sampled:?}"
        );

        let png = session
            .crop_to_png_and_unfreeze(LogicalRect {
                x: 0,
                y: 0,
                width: 800,
                height: 200,
            })
            .expect("crop_to_png_and_unfreeze failed");
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (800, 200));
        let crop_center = img.get_pixel(108, 108).0;
        println!("cropped clean center pixel (108,108) from frozen buffer: {crop_center:?}");
        assert!(
            !(crop_center[0] >= 245 && crop_center[1] <= 10 && crop_center[2] >= 245),
            "cropped frozen buffer must not contain slurp overlay magenta: {crop_center:?}"
        );
        let first = *img.get_pixel(0, 0);
        let has_variance = img.pixels().any(|p| p.0 != first.0);
        let all_opaque = img.pixels().all(|p| p.0[3] == 255);
        assert!(has_variance, "cropped PNG should contain non-uniform pixels");
        assert!(all_opaque, "cropped PNG alpha must be fully opaque");

        std::thread::sleep(Duration::from_millis(50));
        let layers_after = String::from_utf8_lossy(
            &Command::new("niri")
                .args(["msg", "layers"])
                .output()
                .expect("niri msg layers failed")
                .stdout,
        )
        .to_string();
        assert!(
            !layers_after.contains("tack-freeze"),
            "tack-freeze layer should be removed after unfreeze:\n{layers_after}"
        );
    }
}
