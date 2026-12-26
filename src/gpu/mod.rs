pub mod bc_decode;
pub mod hud;
pub mod pm4;
pub mod shader_recompiler;
pub mod texture;

use ash::{khr, vk, Device, Entry, Instance};
use pm4::{BoundTexture, IndexedDraw, RenderTargetConfig};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sdl3::video::Window;
use shader_recompiler::{compile_rdna2_to_spirv, ShaderStage};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::hash::{Hash, Hasher};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use texture::GpuTexture2D;

static NEEDS_SWAPCHAIN_RECREATE: AtomicBool = AtomicBool::new(false);
static SCREENSHOT_REQUESTED: AtomicBool = AtomicBool::new(false);

#[repr(C, align(256))]
struct AlignedShader([u32; 11]);

static UI_VS_CODE: AlignedShader = AlignedShader([0x7E000300, 0xF80008CF, 0x03020100, 0xBF810000, 0, 0, 0, 0, 0, 0, 0]);
static UI_PS_CODE: AlignedShader = AlignedShader([
    0x7E0002FF, 0x3F800000,
    0x7E0202FF, 0x3F800000,
    0x7E0402FF, 0x3F800000,
    0x7E0602FF, 0x3F800000,
    0xF800000F, 0x03020100,
    0xBF810000,
]);

struct SwapchainResources {
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    image_views: Vec<vk::ImageView>,
    extent: vk::Extent2D,
    depth_image: vk::Image,
    depth_memory: vk::DeviceMemory,
    depth_image_view: vk::ImageView,
}

pub struct VulkanPresenter {
    _entry: Entry,
    instance: Instance,
    pdevice: vk::PhysicalDevice,
    surface_loader: khr::surface::Instance,
    surface: vk::SurfaceKHR,
    device: Device,
    graphics_queue: vk::Queue,
    swapchain_loader: khr::swapchain::Device,
    surface_format: vk::SurfaceFormatKHR,
    sc: Mutex<SwapchainResources>,
    descriptor_set_layout: vk::DescriptorSetLayout,
    _descriptor_pool: vk::DescriptorPool,
    descriptor_set: vk::DescriptorSet,
    _default_texture: GpuTexture2D,
    active_texture: Mutex<Option<(usize, u32, u32, GpuTexture2D)>>,
    _command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    staging_buffer: vk::Buffer,
    _staging_memory: vk::DeviceMemory,
    staging_mapped: *mut u8,
    image_available_sem: vk::Semaphore,
    render_finished_sem: vk::Semaphore,
    in_flight_fence: vk::Fence,
    pipeline_cache: Mutex<HashMap<(u64, u64, bool), (vk::Pipeline, vk::PipelineLayout)>>,
    compute_cache: Mutex<HashMap<u64, (vk::Pipeline, vk::PipelineLayout)>>,
}

unsafe impl Send for VulkanPresenter {}
impl VulkanPresenter {
    unsafe fn build_swapchain_resources(
        instance: &Instance,
        pdevice: vk::PhysicalDevice,
        surface_loader: &khr::surface::Instance,
        surface: vk::SurfaceKHR,
        device: &Device,
        swapchain_loader: &khr::swapchain::Device,
        surface_format: vk::SurfaceFormatKHR,
        req_width: u32,
        req_height: u32,
        vsync: bool,
        old_swapchain: vk::SwapchainKHR,
    ) -> Result<SwapchainResources, Box<dyn std::error::Error>> {
        let caps = surface_loader.get_physical_device_surface_capabilities(pdevice, surface)?;
        let extent = if caps.current_extent.width != u32::MAX && caps.current_extent.width > 0 {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: req_width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                height: req_height.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
            }
        };

        let present_modes = surface_loader.get_physical_device_surface_present_modes(pdevice, surface)?;
        let present_mode = if vsync {
            vk::PresentModeKHR::FIFO
        } else if present_modes.contains(&vk::PresentModeKHR::IMMEDIATE) {
            vk::PresentModeKHR::IMMEDIATE
        } else if present_modes.contains(&vk::PresentModeKHR::MAILBOX) {
            vk::PresentModeKHR::MAILBOX
        } else {
            vk::PresentModeKHR::FIFO
        };

        let swapchain_info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface)
            .min_image_count(2.max(caps.min_image_count))
            .image_format(surface_format.format)
            .image_color_space(surface_format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(
                vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::TRANSFER_SRC,
            )
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(caps.current_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(present_mode)
            .clipped(true)
            .old_swapchain(old_swapchain);

        let swapchain = swapchain_loader.create_swapchain(&swapchain_info, None)?;
        let images = swapchain_loader.get_swapchain_images(swapchain)?;

        let image_views: Vec<vk::ImageView> = images
            .iter()
            .map(|&img| {
                let view_info = vk::ImageViewCreateInfo::default()
                    .image(img)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(surface_format.format)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    });
                device.create_image_view(&view_info, None).unwrap()
            })
            .collect();

        let mem_props = instance.get_physical_device_memory_properties(pdevice);
        let depth_img_info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::D32_SFLOAT)
            .extent(vk::Extent3D { width: extent.width, height: extent.height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let depth_image = device.create_image(&depth_img_info, None)?;
        let depth_reqs = device.get_image_memory_requirements(depth_image);
        let depth_mem_idx = mem_props
            .memory_types
            .iter()
            .enumerate()
            .find(|(i, mt)| {
                (depth_reqs.memory_type_bits & (1 << i)) != 0
                    && mt.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })
            .map(|(i, _)| i as u32)
            .ok_or("No device-local memory type for depth buffer")?;
        let depth_alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(depth_reqs.size)
            .memory_type_index(depth_mem_idx);
        let depth_memory = device.allocate_memory(&depth_alloc, None)?;
        device.bind_image_memory(depth_image, depth_memory, 0)?;

        let depth_view_info = vk::ImageViewCreateInfo::default()
            .image(depth_image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(vk::Format::D32_SFLOAT)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::DEPTH,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        let depth_image_view = device.create_image_view(&depth_view_info, None)?;

        Ok(SwapchainResources {
            swapchain,
            images,
            image_views,
            extent,
            depth_image,
            depth_memory,
            depth_image_view,
        })
    }
    fn recreate_swapchain_internal(&self, new_width: u32, new_height: u32, vsync: bool) {
        unsafe {
            let _ = self.device.wait_for_fences(&[self.in_flight_fence], true, 100_000_000);
            let mut sc = self.sc.lock().unwrap();
            let _ = self.device.device_wait_idle();

            for &iv in &sc.image_views {
                self.device.destroy_image_view(iv, None);
            }
            self.device.destroy_image_view(sc.depth_image_view, None);
            self.device.destroy_image(sc.depth_image, None);
            self.device.free_memory(sc.depth_memory, None);

            let w = if new_width == 0 { sc.extent.width } else { new_width };
            let h = if new_height == 0 { sc.extent.height } else { new_height };

            if let Ok(new_sc) = Self::build_swapchain_resources(
                &self.instance,
                self.pdevice,
                &self.surface_loader,
                self.surface,
                &self.device,
                &self.swapchain_loader,
                self.surface_format,
                w,
                h,
                vsync,
                sc.swapchain,
            ) {
                self.swapchain_loader.destroy_swapchain(sc.swapchain, None);
                println!("[Vulkan 1.4] Swapchain active: {}x{}", new_sc.extent.width, new_sc.extent.height);
                *sc = new_sc;
            }
        }
    }

    pub fn resize(&self, new_width: u32, new_height: u32) {
        if new_width > 0 && new_height > 0 {
            NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
        }
    }

    pub fn toggle_vsync(&self) {
        let next_vsync = !hud::is_vsync_enabled();
        hud::set_vsync_flag(next_vsync);
        NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
        println!("[Vulkan 1.4] V-Sync {}", if next_vsync { "ENABLED (FIFO)" } else { "DISABLED (IMMEDIATE)" });
    }

    pub fn request_screenshot(&self) {
        SCREENSHOT_REQUESTED.store(true, Ordering::SeqCst);
    }

    unsafe fn capture_swapchain_bmp(&self, src_image: vk::Image, extent: vk::Extent2D) {
        let _ = self.device.queue_wait_idle(self.graphics_queue);
        let cmd = self.command_buffer;
        let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
        let _ = self.device.begin_command_buffer(
            cmd,
            &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        );

        let to_src = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_access_mask(vk::AccessFlags::MEMORY_READ)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
            .image(src_image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        self.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[to_src],
        );

        let copy_region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width: extent.width,
                height: extent.height,
                depth: 1,
            });
        self.device.cmd_copy_image_to_buffer(
            cmd,
            src_image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            self.staging_buffer,
            &[copy_region],
        );

        let back_to_present = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_access_mask(vk::AccessFlags::TRANSFER_READ)
            .dst_access_mask(vk::AccessFlags::empty())
            .image(src_image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        self.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[back_to_present],
        );

        let _ = self.device.end_command_buffer(cmd);
        let cmds = [cmd];
        let _ = self.device.queue_submit(
            self.graphics_queue,
            &[vk::SubmitInfo::default().command_buffers(&cmds)],
            vk::Fence::null(),
        );
        let _ = self.device.queue_wait_idle(self.graphics_queue);

        let w = extent.width as usize;
        let h = extent.height as usize;
        let pixel_bytes = w * h * 4;
        let raw = std::slice::from_raw_parts(self.staging_mapped, pixel_bytes);
        let is_bgra = self.surface_format.format == vk::Format::B8G8R8A8_UNORM
            || self.surface_format.format == vk::Format::B8G8R8A8_SRGB;

        let mut bmp = Vec::with_capacity(54 + pixel_bytes);
        let file_size = (54 + pixel_bytes) as u32;
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(w as i32).to_le_bytes());
        bmp.extend_from_slice(&(h as i32).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
        bmp.extend_from_slice(&[0u8; 16]);

        for y in (0..h).rev() {
            let row = &raw[y * w * 4..(y + 1) * w * 4];
            if is_bgra {
                bmp.extend_from_slice(row);
            } else {
                for px in row.chunks_exact(4) {
                    bmp.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
        }

        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = fs::create_dir_all("./screenshots");
        let path = format!("./screenshots/ps5_shot_{}.bmp", ts);
        if fs::write(&path, &bmp).is_ok() {
            println!("[Screenshot] Saved {}", path);
            hud::notify_save_activity("SCREENSHOT SAVED (F12)");
        }
    }

    pub fn draw_launcher_ui(&self, items: &[(String, String)], selected_idx: usize, scroll_pos: f32, play_focused: bool, focus_dots: bool, menu_open: bool, menu_focused: bool, menu_idx: usize, menu_items: &[(String, String)], calib_open: bool, calib_idx: usize, keymap_open: bool, keymap_idx: usize, keymap_waiting: bool, keymap_nordic: bool, keymap_binds: &[(String, String)], gear_open: bool, gear_focused: bool, gear_idx: usize, fps_typing: bool, fps_buf: &str, is_fullscreen: bool, audio_enabled: bool) {
        let extent = self.sc.lock().unwrap().extent;
        let verts = hud::build_launcher_ui_vertices(extent.width as f32, extent.height as f32, items, selected_idx, scroll_pos, play_focused, focus_dots, menu_open, menu_focused, menu_idx, menu_items, calib_open, calib_idx, keymap_open, keymap_idx, keymap_waiting, keymap_nordic, keymap_binds, gear_open, gear_focused, gear_idx, fps_typing, fps_buf, is_fullscreen, audio_enabled);
        let vcount = (verts.len() / 8) as u32;
        if vcount == 0 {
            return;
        }
        let vs_spv = compile_rdna2_to_spirv(ShaderStage::Vertex, UI_VS_CODE.0.as_ptr());
        let ps_spv = compile_rdna2_to_spirv(ShaderStage::Fragment, UI_PS_CODE.0.as_ptr());
        let identity: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ];
        self.draw_ui_quads_internal(&vs_spv, &ps_spv, vcount, verts.as_ptr(), &identity);
    }
    pub fn dispatch_compute_spirv(
        &self,
        cs_spirv: &[u32],
        dim_x: u32,
        dim_y: u32,
        dim_z: u32,
        buf_ptr: *mut u8,
        byte_len: usize,
    ) {
        if cs_spirv.is_empty() || byte_len == 0 {
            return;
        }
        let mut h = DefaultHasher::new();
        cs_spirv.hash(&mut h);
        let cs_hash = h.finish();

        unsafe {
            let _ = self.device.wait_for_fences(&[self.in_flight_fence], true, 100_000_000);
            let _ = self.device.queue_wait_idle(self.graphics_queue);

            let (comp_pipe, comp_layout) = {
                let mut cache = self.compute_cache.lock().unwrap();
                if let Some(&cached) = cache.get(&cs_hash) {
                    cached
                } else {
                    let cs_mod = self
                        .device
                        .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(cs_spirv), None)
                        .unwrap();
                    let stage = vk::PipelineShaderStageCreateInfo::default()
                        .stage(vk::ShaderStageFlags::COMPUTE)
                        .module(cs_mod)
                        .name(c"main");
                    let set_layouts = [self.descriptor_set_layout];
                    let layout = self
                        .device
                        .create_pipeline_layout(
                            &vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts),
                            None,
                        )
                        .unwrap();
                    let info = [vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(layout)];
                    let pipe = self
                        .device
                        .create_compute_pipelines(vk::PipelineCache::null(), &info, None)
                        .unwrap()[0];
                    self.device.destroy_shader_module(cs_mod, None);
                    println!("[Vulkan 1.4] Compiled & cached compute pipeline ({:#x})", cs_hash);
                    cache.insert(cs_hash, (pipe, layout));
                    (pipe, layout)
                }
            };

            let copy_len = byte_len.min(3840 * 2160 * 4);
            if !buf_ptr.is_null() {
                ptr::copy_nonoverlapping(buf_ptr, self.staging_mapped, copy_len);
            }

            let buf_info = [vk::DescriptorBufferInfo {
                buffer: self.staging_buffer,
                offset: 0,
                range: copy_len as vk::DeviceSize,
            }];
            let write_ds = [vk::WriteDescriptorSet::default()
                .dst_set(self.descriptor_set)
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&buf_info)];
            self.device.update_descriptor_sets(&write_ds, &[]);

            let cmd = self.command_buffer;
            let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
            let _ = self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            );
            self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, comp_pipe);
            self.device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::COMPUTE,
                comp_layout,
                0,
                &[self.descriptor_set],
                &[],
            );
            self.device.cmd_dispatch(cmd, dim_x, dim_y, dim_z);
            let _ = self.device.end_command_buffer(cmd);

            let cmds = [cmd];
            let _ = self.device.queue_submit(
                self.graphics_queue,
                &[vk::SubmitInfo::default().command_buffers(&cmds)],
                vk::Fence::null(),
            );
            let _ = self.device.queue_wait_idle(self.graphics_queue);

            if !buf_ptr.is_null() {
                ptr::copy_nonoverlapping(self.staging_mapped, buf_ptr, copy_len);
            }
        }
    }

    pub fn new(window: &Window) -> Result<Self, Box<dyn std::error::Error>> {
        unsafe {
            let entry = Entry::load()?;

            let app_info = vk::ApplicationInfo::default()
                .application_name(c"ps5_emu")
                .application_version(vk::make_api_version(0, 0, 1, 0))
                .engine_name(c"ProsperoVK")
                .engine_version(vk::make_api_version(0, 1, 0, 0))
                .api_version(vk::make_api_version(0, 1, 4, 0));

            let display_handle = window.display_handle().map_err(|e| format!("{:?}", e))?.as_raw();
            let window_handle = window.window_handle().map_err(|e| format!("{:?}", e))?.as_raw();

            let extensions = ash_window::enumerate_required_extensions(display_handle)?.to_vec();

            let create_info = vk::InstanceCreateInfo::default()
                .application_info(&app_info)
                .enabled_extension_names(&extensions);

            let instance = entry.create_instance(&create_info, None)?;
            let surface = ash_window::create_surface(&entry, &instance, display_handle, window_handle, None)?;
            let surface_loader = khr::surface::Instance::new(&entry, &instance);

            let pdevices = instance.enumerate_physical_devices()?;
            let pdevice = pdevices
                .into_iter()
                .find(|&pd| {
                    let props = instance.get_physical_device_properties(pd);
                    props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU
                })
                .expect("No discrete Vulkan GPU found");

            let props = instance.get_physical_device_properties(pdevice);
            let gpu_name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy();
            println!("[Vulkan 1.4] Selected GPU: {}", gpu_name);

            let qfamilies = instance.get_physical_device_queue_family_properties(pdevice);
            let queue_family_index = qfamilies
                .iter()
                .enumerate()
                .find(|(i, qf)| {
                    qf.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                        && surface_loader
                            .get_physical_device_surface_support(pdevice, *i as u32, surface)
                            .unwrap_or(false)
                })
                .map(|(i, _)| i as u32)
                .expect("No suitable graphics/present queue family");

            let queue_priorities = [1.0f32];
            let queue_info = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(queue_family_index)
                .queue_priorities(&queue_priorities)];

            let mut dynamic_rendering = vk::PhysicalDeviceDynamicRenderingFeatures::default()
                .dynamic_rendering(true);

            let enabled_features = vk::PhysicalDeviceFeatures::default()
                .sampler_anisotropy(true);

            let device_extensions = [khr::swapchain::NAME.as_ptr()];
            let device_info = vk::DeviceCreateInfo::default()
                .push_next(&mut dynamic_rendering)
                .queue_create_infos(&queue_info)
                .enabled_extension_names(&device_extensions)
                .enabled_features(&enabled_features);

            let device = instance.create_device(pdevice, &device_info, None)?;
            let graphics_queue = device.get_device_queue(queue_family_index, 0);

            let formats = surface_loader.get_physical_device_surface_formats(pdevice, surface)?;
            let surface_format = formats
                .iter()
                .find(|f| f.format == vk::Format::R8G8B8A8_UNORM || f.format == vk::Format::B8G8R8A8_UNORM)
                .copied()
                .unwrap_or(formats[0]);

            let swapchain_loader = khr::swapchain::Device::new(&instance, &device);
            let sc_resources = Self::build_swapchain_resources(
                &instance,
                pdevice,
                &surface_loader,
                surface,
                &device,
                &swapchain_loader,
                surface_format,
                1280,
                720,
                true,
                vk::SwapchainKHR::null(),
            )?;
            let mem_props = instance.get_physical_device_memory_properties(pdevice);
            let bindings = [
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE),
            ];
            let dsl_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            let descriptor_set_layout = device.create_descriptor_set_layout(&dsl_info, None)?;

            let pool_sizes = [
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                    descriptor_count: 1,
                },
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: 1,
                },
            ];
            let dp_info = vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&pool_sizes);
            let descriptor_pool = device.create_descriptor_pool(&dp_info, None)?;

            let layouts = [descriptor_set_layout];
            let ds_alloc = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(&layouts);
            let descriptor_set = device.allocate_descriptor_sets(&ds_alloc)?[0];

            let default_texture = GpuTexture2D::create_rgba8(&instance, pdevice, &device, 1, 1)?;

            let staging_size: vk::DeviceSize = 3840 * 2160 * 4;
            let buf_info = vk::BufferCreateInfo::default()
                .size(staging_size)
                .usage(
                    vk::BufferUsageFlags::TRANSFER_SRC
                        | vk::BufferUsageFlags::TRANSFER_DST
                        | vk::BufferUsageFlags::VERTEX_BUFFER
                        | vk::BufferUsageFlags::INDEX_BUFFER
                        | vk::BufferUsageFlags::STORAGE_BUFFER,
                )
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let staging_buffer = device.create_buffer(&buf_info, None)?;
            let mem_reqs = device.get_buffer_memory_requirements(staging_buffer);

            let mem_type_idx = mem_props
                .memory_types
                .iter()
                .enumerate()
                .find(|(i, mt)| {
                    (mem_reqs.memory_type_bits & (1 << i)) != 0
                        && mt.property_flags.contains(
                            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                        )
                })
                .map(|(i, _)| i as u32)
                .expect("No host-visible memory type found");

            let alloc_info = vk::MemoryAllocateInfo::default()
                .allocation_size(mem_reqs.size)
                .memory_type_index(mem_type_idx);
            let staging_memory = device.allocate_memory(&alloc_info, None)?;
            device.bind_buffer_memory(staging_buffer, staging_memory, 0)?;
            let staging_mapped = device.map_memory(staging_memory, 0, staging_size, vk::MemoryMapFlags::empty())? as *mut u8;

            let pool_info = vk::CommandPoolCreateInfo::default()
                .queue_family_index(queue_family_index)
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            let command_pool = device.create_command_pool(&pool_info, None)?;

            let cmd_alloc = vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1);
            let command_buffer = device.allocate_command_buffers(&cmd_alloc)?[0];

            let image_available_sem = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
            let render_finished_sem = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
            let fence_info = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
            let in_flight_fence = device.create_fence(&fence_info, None)?;

            *(staging_mapped as *mut u32) = 0xFFFF_FFFF;
            device.begin_command_buffer(
                command_buffer,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .image(default_texture.image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_dst],
            );
            let region = vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D { width: 1, height: 1, depth: 1 });
            device.cmd_copy_buffer_to_image(
                command_buffer,
                staging_buffer,
                default_texture.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
            let to_shader = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .image(default_texture.image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });
            device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_shader],
            );
            device.end_command_buffer(command_buffer)?;
            let cmds = [command_buffer];
            device.queue_submit(graphics_queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], vk::Fence::null())?;
            device.queue_wait_idle(graphics_queue)?;

            let img_info = [vk::DescriptorImageInfo {
                sampler: default_texture.sampler,
                image_view: default_texture.view,
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            }];
            let write_ds = [vk::WriteDescriptorSet::default()
                .dst_set(descriptor_set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(&img_info)];
            device.update_descriptor_sets(&write_ds, &[]);

            Ok(Self {
                _entry: entry,
                instance,
                pdevice,
                surface_loader,
                surface,
                device,
                graphics_queue,
                swapchain_loader,
                surface_format,
                sc: Mutex::new(sc_resources),
                descriptor_set_layout,
                _descriptor_pool: descriptor_pool,
                descriptor_set,
                _default_texture: default_texture,
                active_texture: Mutex::new(None),
                _command_pool: command_pool,
                command_buffer,
                staging_buffer,
                _staging_memory: staging_memory,
                staging_mapped,
                image_available_sem,
                render_finished_sem,
                in_flight_fence,
                pipeline_cache: Mutex::new(HashMap::new()),
                compute_cache: Mutex::new(HashMap::new()),
            })
        }
    }

    fn draw_ui_quads_internal(
        &self,
        vs_spirv: &[u32],
        ps_spirv: &[u32],
        vertex_count: u32,
        vertex_ptr: *const f32,
        mvp: &[f32; 16],
    ) {
        let mut h1 = DefaultHasher::new();
        vs_spirv.hash(&mut h1);
        let vs_hash = h1.finish();

        let mut h2 = DefaultHasher::new();
        ps_spirv.hash(&mut h2);
        let ps_hash = h2.finish();

        unsafe {
            if NEEDS_SWAPCHAIN_RECREATE.swap(false, Ordering::SeqCst) {
                self.recreate_swapchain_internal(0, 0, hud::is_vsync_enabled());
            }

            let _ = self.device.wait_for_fences(&[self.in_flight_fence], true, 100_000_000);
            let _ = self.device.reset_fences(&[self.in_flight_fence]);

            let (pipeline, pipeline_layout) = self.get_or_create_pipeline(vs_spirv, ps_spirv, vs_hash, ps_hash, false);

            let vb_offset: u64 = 0x100_0000;
            let vb_bytes = (vertex_count as usize) * 32;
            if !vertex_ptr.is_null() && vb_bytes > 0 {
                ptr::copy_nonoverlapping(vertex_ptr as *const u8, self.staging_mapped.add(vb_offset as usize), vb_bytes);
            }

            let sc = self.sc.lock().unwrap();
            let img_idx = match self.swapchain_loader.acquire_next_image(
                sc.swapchain,
                16_000_000,
                self.image_available_sem,
                vk::Fence::null(),
            ) {
                Ok((idx, false)) => idx,
                Ok((_, true)) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    drop(sc);
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
                    return;
                }
                Err(_) => {
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    return;
                }
            };
            let dst_image = sc.images[img_idx as usize];
            let dst_view = sc.image_views[img_idx as usize];
            let extent = sc.extent;

            let cmd = self.command_buffer;
            let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
            let _ = self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            );

            let barrier_to_color = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .image(dst_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            let barrier_to_depth = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
                .image(sc.depth_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::DEPTH,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier_to_color, barrier_to_depth],
            );

            let clear_val = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.02, 0.03, 0.08, 1.0],
                },
            };
            let color_attachment = [vk::RenderingAttachmentInfo::default()
                .image_view(dst_view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(clear_val)];

            let depth_clear = vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 },
            };
            let depth_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(sc.depth_image_view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .clear_value(depth_clear);

            let render_area = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent,
            };
            let begin_rendering = vk::RenderingInfo::default()
                .render_area(render_area)
                .layer_count(1)
                .color_attachments(&color_attachment)
                .depth_attachment(&depth_attachment);

            self.device.cmd_begin_rendering(cmd, &begin_rendering);
            self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            let viewports = [vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: extent.width as f32,
                height: extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }];
            let scissors = [vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent,
            }];
            self.device.cmd_set_viewport(cmd, 0, &viewports);
            self.device.cmd_set_scissor(cmd, 0, &scissors);
            self.device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline_layout,
                0,
                &[self.descriptor_set],
                &[],
            );
            let mvp_bytes = std::slice::from_raw_parts(mvp.as_ptr() as *const u8, 64);
            self.device.cmd_push_constants(cmd, pipeline_layout, vk::ShaderStageFlags::VERTEX, 0, mvp_bytes);
            self.device.cmd_bind_vertex_buffers(cmd, 0, &[self.staging_buffer], &[vb_offset]);
            self.device.cmd_draw(cmd, vertex_count, 1, 0, 0);
            self.device.cmd_end_rendering(cmd);

            let barrier_to_present = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::empty())
                .image(dst_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier_to_present],
            );

            let _ = self.device.end_command_buffer(cmd);

            let wait_sems = [self.image_available_sem];
            let signal_sems = [self.render_finished_sem];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let cmds = [cmd];

            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait_sems)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(&cmds)
                .signal_semaphores(&signal_sems);

            let _ = self.device.queue_submit(self.graphics_queue, &[submit], self.in_flight_fence);

            let swapchains = [sc.swapchain];
            let indices = [img_idx];
            let present_info = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal_sems)
                .swapchains(&swapchains)
                .image_indices(&indices);

            if matches!(
                self.swapchain_loader.queue_present(self.graphics_queue, &present_info),
                Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR)
            ) {
                NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
            }
        }
    }
    unsafe fn get_or_create_pipeline(
        &self,
        vs_spirv: &[u32],
        ps_spirv: &[u32],
        vs_hash: u64,
        ps_hash: u64,
        alpha_blend: bool,
    ) -> (vk::Pipeline, vk::PipelineLayout) {
        let mut cache = self.pipeline_cache.lock().unwrap();
        if let Some(&cached) = cache.get(&(vs_hash, ps_hash, alpha_blend)) {
            return cached;
        }

        let vs_module = self
            .device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(vs_spirv), None)
            .unwrap();
        let ps_module = self
            .device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(ps_spirv), None)
            .unwrap();

        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vs_module)
                .name(c"main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(ps_module)
                .name(c"main"),
        ];

        let binding_desc = [vk::VertexInputBindingDescription {
            binding: 0,
            stride: 32,
            input_rate: vk::VertexInputRate::VERTEX,
        }];
        let attr_desc = [
            vk::VertexInputAttributeDescription {
                location: 0,
                binding: 0,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: 0,
            },
            vk::VertexInputAttributeDescription {
                location: 1,
                binding: 0,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: 16,
            },
            vk::VertexInputAttributeDescription {
                location: 2,
                binding: 0,
                format: vk::Format::R32G32_SFLOAT,
                offset: 0,
            },
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&binding_desc)
            .vertex_attribute_descriptions(&attr_desc);

        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);

        let viewport_state = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);

        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic_state = vk::PipelineDynamicStateCreateInfo::default()
            .dynamic_states(&dynamic_states);

        let rasterizer = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::CLOCKWISE)
            .line_width(1.0);

        let multisampling = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);

        let depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(true)
            .depth_write_enable(!alpha_blend)
            .depth_compare_op(vk::CompareOp::LESS_OR_EQUAL)
            .depth_bounds_test_enable(false)
            .stencil_test_enable(false);

        let color_blend_attachment = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(alpha_blend)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
            .alpha_blend_op(vk::BlendOp::ADD)];
        let color_blending = vk::PipelineColorBlendStateCreateInfo::default()
            .attachments(&color_blend_attachment);

        let push_ranges = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: 64,
        }];
        let set_layouts = [self.descriptor_set_layout];
        let new_layout = self
            .device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&push_ranges),
                None,
            )
            .unwrap();

        let color_formats = [self.surface_format.format];
        let mut rendering_info = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&color_formats)
            .depth_attachment_format(vk::Format::D32_SFLOAT);

        let pipeline_info = [vk::GraphicsPipelineCreateInfo::default()
            .push_next(&mut rendering_info)
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&input_assembly)
            .viewport_state(&viewport_state)
            .dynamic_state(&dynamic_state)
            .rasterization_state(&rasterizer)
            .multisample_state(&multisampling)
            .depth_stencil_state(&depth_stencil)
            .color_blend_state(&color_blending)
            .layout(new_layout)];

        let new_pipe = self
            .device
            .create_graphics_pipelines(vk::PipelineCache::null(), &pipeline_info, None)
            .unwrap()[0];

        self.device.destroy_shader_module(vs_module, None);
        self.device.destroy_shader_module(ps_module, None);

        println!(
            "[Vulkan 1.4] Compiled & cached dynamic 3D+HUD pipeline ({:#x}, {:#x}, blend={})",
            vs_hash, ps_hash, alpha_blend
        );
        cache.insert((vs_hash, ps_hash, alpha_blend), (new_pipe, new_layout));
        (new_pipe, new_layout)
    }
    pub fn draw_3d_spirv(
        &self,
        vs_spirv: &[u32],
        ps_spirv: &[u32],
        vertex_count: u32,
        vertex_ptr: *const f32,
        mvp: &[f32; 16],
        texture: BoundTexture,
        indexed: Option<IndexedDraw>,
        alpha_blend: bool,
        rtt: RenderTargetConfig,
    ) {
        let mut h1 = DefaultHasher::new();
        vs_spirv.hash(&mut h1);
        let vs_hash = h1.finish();

        let mut h2 = DefaultHasher::new();
        ps_spirv.hash(&mut h2);
        let ps_hash = h2.finish();

        unsafe {
            if NEEDS_SWAPCHAIN_RECREATE.swap(false, Ordering::SeqCst) {
                self.recreate_swapchain_internal(0, 0, hud::is_vsync_enabled());
            }

            let _ = self.device.wait_for_fences(&[self.in_flight_fence], true, 100_000_000);
            let _ = self.device.reset_fences(&[self.in_flight_fence]);

            let (pipeline, pipeline_layout) =
                self.get_or_create_pipeline(vs_spirv, ps_spirv, vs_hash, ps_hash, alpha_blend);

            if texture.addr != 0 && texture.width > 0 && texture.height > 0 {
                let mut tex_slot = self.active_texture.lock().unwrap();
                let needs_upload = match *tex_slot {
                    Some((addr, w, h, _)) => addr != texture.addr || w != texture.width || h != texture.height,
                    None => true,
                };
                if needs_upload {
                    if let Ok(gpu_tex) = GpuTexture2D::create_rgba8(
                        &self.instance,
                        self.pdevice,
                        &self.device,
                        texture.width,
                        texture.height,
                    ) {
                        let decoded = bc_decode::decode_texture_to_rgba8(
                            texture.addr,
                            texture.width,
                            texture.height,
                            texture.format,
                        );
                        ptr::copy_nonoverlapping(decoded.as_ptr(), self.staging_mapped, decoded.len());

                        let cmd = self.command_buffer;
                        let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
                        let _ = self.device.begin_command_buffer(
                            cmd,
                            &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                        );
                        let to_dst = vk::ImageMemoryBarrier::default()
                            .old_layout(vk::ImageLayout::UNDEFINED)
                            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                            .src_access_mask(vk::AccessFlags::empty())
                            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .image(gpu_tex.image)
                            .subresource_range(vk::ImageSubresourceRange {
                                aspect_mask: vk::ImageAspectFlags::COLOR,
                                base_mip_level: 0,
                                level_count: gpu_tex.mip_levels,
                                base_array_layer: 0,
                                layer_count: 1,
                            });
                        self.device.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::TOP_OF_PIPE,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &[to_dst],
                        );
                        let region = vk::BufferImageCopy::default()
                            .image_subresource(vk::ImageSubresourceLayers {
                                aspect_mask: vk::ImageAspectFlags::COLOR,
                                mip_level: 0,
                                base_array_layer: 0,
                                layer_count: 1,
                            })
                            .image_extent(vk::Extent3D {
                                width: texture.width,
                                height: texture.height,
                                depth: 1,
                            });
                        self.device.cmd_copy_buffer_to_image(
                            cmd,
                            self.staging_buffer,
                            gpu_tex.image,
                            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                            &[region],
                        );
                        gpu_tex.record_generate_mipmaps(
                            &self.device,
                            cmd,
                            texture.width,
                            texture.height,
                        );
                        let _ = self.device.end_command_buffer(cmd);
                        let cmds = [cmd];
                        let _ = self.device.queue_submit(
                            self.graphics_queue,
                            &[vk::SubmitInfo::default().command_buffers(&cmds)],
                            vk::Fence::null(),
                        );
                        let _ = self.device.queue_wait_idle(self.graphics_queue);

                        let img_info = [vk::DescriptorImageInfo {
                            sampler: gpu_tex.sampler,
                            image_view: gpu_tex.view,
                            image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        }];
                        let write_ds = [vk::WriteDescriptorSet::default()
                            .dst_set(self.descriptor_set)
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                            .image_info(&img_info)];
                        self.device.update_descriptor_sets(&write_ds, &[]);
                        println!(
                            "[Vulkan 1.4] Uploaded {}x{} {:?} texture with {} mip levels & 16x anisotropy",
                            texture.width, texture.height, texture.format, gpu_tex.mip_levels
                        );
                        *tex_slot = Some((texture.addr, texture.width, texture.height, gpu_tex));
                    }
                }
            }
            let vb_offset: u64 = 0x100_0000;
            let upload_vert_count = if let Some(idx_draw) = indexed {
                let mut max_idx = 0u32;
                if idx_draw.index_addr != 0 && idx_draw.index_count > 0 {
                    if idx_draw.index_is_u32 {
                        let s = std::slice::from_raw_parts(idx_draw.index_addr as *const u32, idx_draw.index_count as usize);
                        max_idx = s.iter().copied().max().unwrap_or(0);
                    } else {
                        let s = std::slice::from_raw_parts(idx_draw.index_addr as *const u16, idx_draw.index_count as usize);
                        max_idx = s.iter().map(|&v| v as u32).max().unwrap_or(0);
                    }
                }
                max_idx + 1
            } else {
                vertex_count
            };

            let vb_bytes = (upload_vert_count as usize) * 32;
            if !vertex_ptr.is_null() && vb_bytes > 0 {
                ptr::copy_nonoverlapping(vertex_ptr as *const u8, self.staging_mapped.add(vb_offset as usize), vb_bytes);
            }

            let ib_offset = vb_offset + (vb_bytes as u64) + 256;
            let mut ib_bytes = 0u64;
            if let Some(idx_draw) = indexed {
                if idx_draw.index_addr != 0 && idx_draw.index_count > 0 {
                    let elem_size = if idx_draw.index_is_u32 { 4 } else { 2 };
                    ib_bytes = (idx_draw.index_count as u64) * elem_size;
                    ptr::copy_nonoverlapping(
                        idx_draw.index_addr as *const u8,
                        self.staging_mapped.add(ib_offset as usize),
                        ib_bytes as usize,
                    );
                }
            }

            let sc = self.sc.lock().unwrap();
            let img_idx = match self.swapchain_loader.acquire_next_image(
                sc.swapchain,
                16_000_000,
                self.image_available_sem,
                vk::Fence::null(),
            ) {
                Ok((idx, false)) => idx,
                Ok((_, true)) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    drop(sc);
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
                    return;
                }
                Err(_) => {
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    return;
                }
            };
            let dst_image = sc.images[img_idx as usize];
            let dst_view = sc.image_views[img_idx as usize];
            let extent = sc.extent;

            let is_rtt = rtt.rtt_addr != 0 && rtt.rtt_width > 0 && rtt.rtt_height > 0;
            let render_extent = if is_rtt {
                vk::Extent2D {
                    width: rtt.rtt_width.min(extent.width),
                    height: rtt.rtt_height.min(extent.height),
                }
            } else {
                extent
            };

            let cmd = self.command_buffer;
            let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
            let _ = self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            );

            let barrier_to_color = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .image(dst_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            let barrier_to_depth = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
                .image(sc.depth_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::DEPTH,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier_to_color, barrier_to_depth],
            );
            let clear_val = vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.05, 0.07, 0.14, 1.0],
                },
            };
            let color_attachment = [vk::RenderingAttachmentInfo::default()
                .image_view(dst_view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(clear_val)];

            let depth_clear = vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 },
            };
            let depth_attachment = vk::RenderingAttachmentInfo::default()
                .image_view(sc.depth_image_view)
                .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .clear_value(depth_clear);

            let render_area = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: render_extent,
            };
            let begin_rendering = vk::RenderingInfo::default()
                .render_area(render_area)
                .layer_count(1)
                .color_attachments(&color_attachment)
                .depth_attachment(&depth_attachment);

            self.device.cmd_begin_rendering(cmd, &begin_rendering);
            self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            let viewports = [vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: render_extent.width as f32,
                height: render_extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }];
            let scissors = [vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: render_extent,
            }];
            self.device.cmd_set_viewport(cmd, 0, &viewports);
            self.device.cmd_set_scissor(cmd, 0, &scissors);
            self.device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline_layout,
                0,
                &[self.descriptor_set],
                &[],
            );
            let mvp_bytes = std::slice::from_raw_parts(mvp.as_ptr() as *const u8, 64);
            self.device.cmd_push_constants(cmd, pipeline_layout, vk::ShaderStageFlags::VERTEX, 0, mvp_bytes);
            self.device.cmd_bind_vertex_buffers(cmd, 0, &[self.staging_buffer], &[vb_offset]);

            if let Some(idx_draw) = indexed {
                let index_type = if idx_draw.index_is_u32 {
                    vk::IndexType::UINT32
                } else {
                    vk::IndexType::UINT16
                };
                self.device.cmd_bind_index_buffer(cmd, self.staging_buffer, ib_offset, index_type);
                self.device.cmd_draw_indexed(cmd, idx_draw.index_count, 1, 0, 0, 0);
            } else {
                self.device.cmd_draw(cmd, vertex_count, 1, 0, 0);
            }

            if !is_rtt {
                let cached_count = self.pipeline_cache.lock().map(|c| c.len()).unwrap_or(1);
                let hud_verts = hud::record_draw_and_build_vertices(
                    extent.width as f32,
                    extent.height as f32,
                    cached_count,
                );
                let hud_vert_count = (hud_verts.len() / 8) as u32;
                if hud_vert_count > 0 {
                    let hud_offset = ib_offset + ib_bytes + 256;
                    let hud_bytes = hud_verts.len() * 4;
                    ptr::copy_nonoverlapping(
                        hud_verts.as_ptr() as *const u8,
                        self.staging_mapped.add(hud_offset as usize),
                        hud_bytes,
                    );
                    let identity: [f32; 16] = [
                        1.0, 0.0, 0.0, 0.0,
                        0.0, 1.0, 0.0, 0.0,
                        0.0, 0.0, 1.0, 0.0,
                        0.0, 0.0, 0.0, 1.0,
                    ];
                    let id_bytes = std::slice::from_raw_parts(identity.as_ptr() as *const u8, 64);
                    self.device.cmd_push_constants(cmd, pipeline_layout, vk::ShaderStageFlags::VERTEX, 0, id_bytes);
                    self.device.cmd_bind_vertex_buffers(cmd, 0, &[self.staging_buffer], &[hud_offset]);
                    self.device.cmd_draw(cmd, hud_vert_count, 1, 0, 0);
                }
            }

            self.device.cmd_end_rendering(cmd);
            if is_rtt {
                let to_src = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                    .image(dst_image)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    });
                self.device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_src],
                );
                let copy_region = vk::BufferImageCopy::default()
                    .buffer_offset(0)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_extent(vk::Extent3D {
                        width: render_extent.width,
                        height: render_extent.height,
                        depth: 1,
                    });
                self.device.cmd_copy_image_to_buffer(
                    cmd,
                    dst_image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.staging_buffer,
                    &[copy_region],
                );
                let to_present = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                    .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                    .src_access_mask(vk::AccessFlags::TRANSFER_READ)
                    .dst_access_mask(vk::AccessFlags::empty())
                    .image(dst_image)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    });
                self.device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_present],
                );
            } else {
                let barrier_to_present = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                    .dst_access_mask(vk::AccessFlags::empty())
                    .image(dst_image)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    });

                self.device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier_to_present],
                );
            }

            let _ = self.device.end_command_buffer(cmd);

            let wait_sems = [self.image_available_sem];
            let signal_sems = [self.render_finished_sem];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let cmds = [cmd];

            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait_sems)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(&cmds)
                .signal_semaphores(&signal_sems);

            let _ = self.device.queue_submit(self.graphics_queue, &[submit], self.in_flight_fence);

            if is_rtt {
                let _ = self.device.queue_wait_idle(self.graphics_queue);
                let rtt_bytes = (render_extent.width * render_extent.height * 4) as usize;
                ptr::copy_nonoverlapping(self.staging_mapped, rtt.rtt_addr as *mut u8, rtt_bytes);
                let mut tex_slot = self.active_texture.lock().unwrap();
                *tex_slot = None;
            }

            let swapchains = [sc.swapchain];
            let indices = [img_idx];
            let present_info = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal_sems)
                .swapchains(&swapchains)
                .image_indices(&indices);

            if matches!(
                self.swapchain_loader.queue_present(self.graphics_queue, &present_info),
                Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR)
            ) {
                NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
            }

            if SCREENSHOT_REQUESTED.swap(false, Ordering::SeqCst) {
                self.capture_swapchain_bmp(dst_image, extent);
            }
        }
    }
    pub fn present_framebuffer(&self, guest_pixels: *const u8, width: u32, height: u32) {
        unsafe {
            if NEEDS_SWAPCHAIN_RECREATE.swap(false, Ordering::SeqCst) {
                self.recreate_swapchain_internal(0, 0, hud::is_vsync_enabled());
            }

            let _ = self.device.wait_for_fences(&[self.in_flight_fence], true, 100_000_000);
            let _ = self.device.reset_fences(&[self.in_flight_fence]);

            let sc = self.sc.lock().unwrap();
            let img_idx = match self.swapchain_loader.acquire_next_image(
                sc.swapchain,
                16_000_000,
                self.image_available_sem,
                vk::Fence::null(),
            ) {
                Ok((idx, false)) => idx,
                Ok((_, true)) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    drop(sc);
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
                    return;
                }
                Err(_) => {
                    let _ = self.device.queue_submit(self.graphics_queue, &[], self.in_flight_fence);
                    return;
                }
            };
            let dst_image = sc.images[img_idx as usize];
            let extent = sc.extent;

            let copy_w = width.min(extent.width);
            let copy_h = height.min(extent.height);
            let byte_len = (copy_w * copy_h * 4) as usize;

            if !guest_pixels.is_null() && byte_len > 0 {
                ptr::copy_nonoverlapping(guest_pixels, self.staging_mapped, byte_len);
            }

            let cmd = self.command_buffer;
            let _ = self.device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty());
            let _ = self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            );

            let barrier_to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .image(dst_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier_to_dst],
            );

            let region = vk::BufferImageCopy::default()
                .buffer_offset(0)
                .buffer_row_length(0)
                .buffer_image_height(0)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width: copy_w,
                    height: copy_h,
                    depth: 1,
                });

            self.device.cmd_copy_buffer_to_image(
                cmd,
                self.staging_buffer,
                dst_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );

            let barrier_to_present = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::empty())
                .image(dst_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier_to_present],
            );

            let _ = self.device.end_command_buffer(cmd);

            let wait_sems = [self.image_available_sem];
            let signal_sems = [self.render_finished_sem];
            let wait_stages = [vk::PipelineStageFlags::TRANSFER];
            let cmds = [cmd];

            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait_sems)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(&cmds)
                .signal_semaphores(&signal_sems);

            let _ = self.device.queue_submit(self.graphics_queue, &[submit], self.in_flight_fence);

            let swapchains = [sc.swapchain];
            let indices = [img_idx];
            let present_info = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal_sems)
                .swapchains(&swapchains)
                .image_indices(&indices);

            if matches!(
                self.swapchain_loader.queue_present(self.graphics_queue, &present_info),
                Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR)
            ) {
                NEEDS_SWAPCHAIN_RECREATE.store(true, Ordering::SeqCst);
            }

            if SCREENSHOT_REQUESTED.swap(false, Ordering::SeqCst) {
                self.capture_swapchain_bmp(dst_image, extent);
            }
        }
    }
}
