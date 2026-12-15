gpui: `Application::with_image_decoder` replaces raster decoding for `img` resources and in-memory images. The default `image` feature retains the built-in decoder. [Configure image support](#migration) if you disable defaults or set window icons.

## Configure image support

To omit the built-in decoder, disable default features on both `gpui` and `gpui_platform`, retaining any other features your application needs. To keep the previous behavior with defaults disabled, enable `image` on `gpui_platform`, which also enables `gpui/image`. The `headless-renderer` feature still uses `image` for pixel readback but does not enable its codecs.

Pass an `Arc<dyn ImageDecoder>` to `Application::with_image_decoder`. Return `Ok(None)` for unrecognized bytes so GPUI can try SVG, and an error for invalid data in a recognized format. Return decoded BGRA pixels with `ImageFrame::from_bgra` and `RenderImage::from_frames`. For direct decoding use `image.to_image_data_with(cx.svg_renderer(), cx.image_decoder().as_ref())`; `to_image_data` uses the built-in decoder. Use `Img::extensions_for(cx)` instead of `Img::extensions()` and `RenderImage::frame_duration` instead of `delay`.

In headless, visual test, and benchmark contexts, call `cx.update(|app| app.set_image_decoder(decoder))` before loading images. The built-in decoder no longer lists TGA because it cannot identify TGA from resource bytes.

`WindowOptions::icon` and `WindowParams::icon` now take `Option<Arc<ImageFrame>>`. For BGRA bytes, use `ImageFrame::from_bgra`. With `gpui/image`, convert an owned `image::RgbaImage` before sharing it: `Some(Arc::new(ImageFrame::from_rgba(icon, Duration::ZERO)?))`. `RenderImage::new` and `RenderImage::delay` also require `gpui/image`.

Match `ImageCacheError::Other` for raster decoder errors. Converting an `image::ImageError` now preserves the cause there instead of producing the deprecated `ImageCacheError::Image` variant. Use `error.downcast_ref::<image::ImageError>()` on the `Other` payload if you need the concrete error. The old variant remains available with `gpui/image` for one release.

SVG rendering remains available without `image`, but raster content inside SVGs uses `resvg` rather than the application decoder and is disabled without the feature. Windows still writes the original clipboard image bytes without `image`, but omits the additional PNG conversion.
