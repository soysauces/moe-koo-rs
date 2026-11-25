use std::collections::HashMap;
use std::io::{Cursor, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use base64::Engine;
use image::DynamicImage;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui_image::StatefulImage;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;

/// 封面：检测终端支持的图片协议，缓存解码结果，按帧渲染。
pub struct Covers {
    picker: Picker,
    protocols: HashMap<PathBuf, StatefulProtocol>,
}

impl Covers {
    /// 必须是进入备用屏幕**之前**调用：要向终端发查询序列并读回响应。
    /// 检测失败时退回半块字符（所有终端都能显示，只是分辨率低）。
    pub fn detect() -> Self {
        // 重定向到文件/管道时没有终端会应答查询，直接等待只会卡住，所以先看是不是真终端。
        let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        let picker = if interactive {
            Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks())
        } else {
            Picker::halfblocks()
        };
        Self {
            picker,
            protocols: HashMap::new(),
        }
    }

    pub fn protocol_name(&self) -> String {
        format!("{:?}", self.picker.protocol_type())
    }

    pub fn has(&self, path: &Path) -> bool {
        self.protocols.contains_key(path)
    }

    pub fn insert(&mut self, path: PathBuf, image: DynamicImage) {
        let protocol = self.picker.new_resize_protocol(image);
        self.protocols.insert(path, protocol);
    }

    pub fn clear(&mut self) {
        self.protocols.clear();
    }

    /// 测试用：跳过终端查询，直接走半块协议。
    #[cfg(test)]
    pub fn for_test() -> Self {
        Self {
            picker: Picker::halfblocks(),
            protocols: HashMap::new(),
        }
    }

    /// 渲染成功返回 true，调用方据此决定要不要画占位文案。
    pub fn render(&mut self, frame: &mut Frame, area: Rect, path: &Path) -> bool {
        let Some(protocol) = self.protocols.get_mut(path) else {
            return false;
        };
        frame.render_stateful_widget(StatefulImage::new(), area, protocol);
        true
    }
}

pub struct Job {
    pub path: PathBuf,
    pub url: String,
}

pub struct Done {
    pub path: PathBuf,
    pub result: Result<DynamicImage, String>,
}

/// 下载 + 解码都在后台线程，主线程只收 `DynamicImage`。
pub struct Downloader {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

impl Downloader {
    pub fn spawn(cache_dir: PathBuf, proxy: Option<String>) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (done_tx, done_rx) = mpsc::channel::<Done>();

        thread::spawn(move || {
            let _ = std::fs::create_dir_all(&cache_dir);

            let mut builder = reqwest::blocking::Client::builder()
                .user_agent(concat!("bangumi-rs/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30));
            if let Some(proxy) = proxy.as_deref() {
                match reqwest::Proxy::all(proxy) {
                    Ok(proxy) => builder = builder.proxy(proxy),
                    Err(err) => {
                        let _ = done_tx.send(Done {
                            path: PathBuf::new(),
                            result: Err(format!("代理地址无效: {err}")),
                        });
                        return;
                    }
                }
            }

            let client = match builder.build() {
                Ok(client) => client,
                Err(err) => {
                    let _ = done_tx.send(Done {
                        path: PathBuf::new(),
                        result: Err(format!("初始化下载客户端失败: {err}")),
                    });
                    return;
                }
            };

            while let Ok(job) = job_rx.recv() {
                let result = fetch_cover(&client, &cache_dir, &job.url);
                if done_tx
                    .send(Done {
                        path: job.path,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        Self {
            jobs: job_tx,
            done: done_rx,
        }
    }

    pub fn request(&self, job: Job) -> Result<()> {
        self.jobs
            .send(job)
            .map_err(|_| anyhow::anyhow!("封面下载线程已退出"))
    }

    pub fn try_recv(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }
}

pub(crate) fn fetch_cover(
    client: &reqwest::blocking::Client,
    cache_dir: &Path,
    url: &str,
) -> Result<DynamicImage, String> {
    let file = cache_dir.join(cache_name(url));

    let bytes = if file.exists() {
        std::fs::read(&file).map_err(|err| format!("读取封面缓存失败: {err}"))?
    } else {
        let bytes = client
            .get(url)
            .send()
            .map_err(|err| format!("下载封面失败: {err}"))?
            .error_for_status()
            .map_err(|err| format!("封面地址返回错误: {err}"))?
            .bytes()
            .map_err(|err| format!("读取封面数据失败: {err}"))?
            .to_vec();
        // 缓存写失败只影响下次要不要重下，不该挡住显示
        let _ = std::fs::write(&file, &bytes);
        bytes
    };

    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| format!("无法识别封面格式: {err}"))?
        .decode()
        .map_err(|err| format!("封面解码失败: {err}"))
}

pub(crate) fn cover_data_url(
    client: &reqwest::blocking::Client,
    cache_dir: &Path,
    url: &str,
) -> Result<String, String> {
    let image = fetch_cover(client, cache_dir, url)?;
    let image = image.resize(600, u32::MAX, image::imageops::FilterType::Triangle);
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|err| format!("封面编码失败: {err}"))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    ))
}

fn cache_name(url: &str) -> String {
    let base = url.rsplit('/').next().unwrap_or_default();
    let name: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if name.is_empty() {
        "cover.jpg".to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_name_strips_path_and_query() {
        assert_eq!(
            cache_name("https://lain.bgm.tv/pic/cover/l/13/c5/400602_ZI8Y9.jpg"),
            "400602_ZI8Y9.jpg"
        );
        // 查询串里的参数会被过滤成纯 ASCII，避免生成非法文件名
        assert_eq!(
            cache_name("https://x/y.jpg?token=abc&x=1"),
            "y.jpgtokenabcx1"
        );
        assert_eq!(cache_name("https://x/"), "cover.jpg");
    }

    /// 联网冒烟测试，默认不跑：
    /// $env:BANGUMI_RS_COVER_URL = "https://lain.bgm.tv/..."; $env:BANGUMI_RS_PROXY = "http://127.0.0.1:7897"
    /// cargo test -- --ignored downloads_and_renders_a_real_cover
    #[test]
    #[ignore = "需要网络，手动运行"]
    fn downloads_and_renders_a_real_cover() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let url = std::env::var("BANGUMI_RS_COVER_URL").expect("需要设置 BANGUMI_RS_COVER_URL");
        let cache_dir = std::env::temp_dir().join("bangumi-rs-cover-test");
        std::fs::create_dir_all(&cache_dir).expect("创建缓存目录");

        let mut builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(30));
        if let Ok(proxy) = std::env::var("BANGUMI_RS_PROXY") {
            builder = builder.proxy(reqwest::Proxy::all(proxy).expect("代理地址"));
        }
        let client = builder.build().expect("客户端");

        let image = fetch_cover(&client, &cache_dir, &url).expect("下载并解码封面");
        assert!(image.width() > 0 && image.height() > 0, "封面尺寸异常");
        assert!(
            cache_dir.join(cache_name(&url)).exists(),
            "封面没有落盘缓存"
        );

        // 用最保守的半块协议验证渲染链路（不碰终端查询）
        let mut covers = Covers {
            picker: Picker::halfblocks(),
            protocols: HashMap::new(),
        };
        let path = PathBuf::from("/tmp/cover-test");
        covers.insert(path.clone(), image);
        assert!(covers.has(&path));

        let mut terminal = Terminal::new(TestBackend::new(40, 12)).expect("terminal");
        terminal
            .draw(|frame| {
                assert!(covers.render(frame, frame.area(), &path));
            })
            .expect("draw");
    }
}
