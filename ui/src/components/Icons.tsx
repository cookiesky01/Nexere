/**
 * 图标库。
 *
 * 为什么不用图标字体 / emoji：emoji 的字形和基线完全由系统决定，
 * Windows 上是彩色的、Linux 上可能缺字、缩放到 12px 会糊成一团，
 * 按钮贴排在一起时高矮还参差不齐。这里全部用 16×16 的内联 SVG：
 * - `currentColor` 描边，跟随主题和 hover 自动变色
 * - 线宽统一 1.6，圆头圆角，视觉重量一致
 * - 零依赖、零网络请求，打包体积可以忽略
 *
 * 新增图标时照抄这个结构，保持 viewBox / stroke 参数不变即可。
 */
import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement> & { size?: number };

function Svg({ size = 16, children, ...rest }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...rest}
    >
      {children}
    </svg>
  );
}

/** 返回上级 */
export const IconArrowUp = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 12.5V3.5M8 3.5 4 7.5M8 3.5l4 4" />
  </Svg>
);

/** 返回上一页 */
export const IconArrowLeft = (p: IconProps) => (
  <Svg {...p}>
    <path d="M12.5 8h-9M3.5 8l4-4M3.5 8l4 4" />
  </Svg>
);

/** 前进下一页 */
export const IconArrowRight = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3.5 8h9M12.5 8l-4-4M12.5 8l-4 4" />
  </Svg>
);

/** 刷新 */
export const IconRefresh = (p: IconProps) => (
  <Svg {...p}>
    <path d="M13.2 8a5.2 5.2 0 1 1-1.6-3.7" />
    <path d="M13.4 2.4v3.2h-3.2" />
  </Svg>
);

/** 新建 */
export const IconPlus = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 3.2v9.6M3.2 8h9.6" />
  </Svg>
);

/** 新建文件夹 */
export const IconFolderPlus = (p: IconProps) => (
  <Svg {...p}>
    <path d="M1.8 4.2c0-.6.5-1.1 1.1-1.1h2.7l1.4 1.5h5.1c.6 0 1.1.5 1.1 1.1v5.9c0 .6-.5 1.1-1.1 1.1H2.9c-.6 0-1.1-.5-1.1-1.1V4.2Z" />
    <path d="M8 7v3.2M6.4 8.6h3.2" />
  </Svg>
);

/** 亮色主题：太阳 */
export const IconSun = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="8" cy="8" r="3" />
    <path d="M8 1.4v1.3M8 13.3v1.3M14.6 8h-1.3M2.7 8H1.4M12.6 3.4l-.9.9M4.3 11.7l-.9.9M12.6 12.6l-.9-.9M4.3 4.3l-.9-.9" />
  </Svg>
);

/** 暗色主题：月亮 */
export const IconMoon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M13 9.8A5.6 5.6 0 0 1 6.2 3a5.6 5.6 0 1 0 6.8 6.8Z" />
  </Svg>
);

/** 设置 */
export const IconSettings = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="8" cy="8" r="2.1" />
    <path d="M12.9 9.6a1.2 1.2 0 0 0 .24 1.32l.04.04a1.45 1.45 0 1 1-2.05 2.05l-.04-.04a1.2 1.2 0 0 0-1.32-.24 1.2 1.2 0 0 0-.73 1.1v.11a1.45 1.45 0 1 1-2.9 0v-.06a1.2 1.2 0 0 0-.78-1.1 1.2 1.2 0 0 0-1.32.24l-.04.04a1.45 1.45 0 1 1-2.05-2.05l.04-.04a1.2 1.2 0 0 0 .24-1.32 1.2 1.2 0 0 0-1.1-.73h-.11a1.45 1.45 0 1 1 0-2.9h.06a1.2 1.2 0 0 0 1.1-.78 1.2 1.2 0 0 0-.24-1.32l-.04-.04A1.45 1.45 0 1 1 3.9 2.1l.04.04a1.2 1.2 0 0 0 1.32.24h.06a1.2 1.2 0 0 0 .73-1.1v-.11a1.45 1.45 0 0 1 2.9 0v.06a1.2 1.2 0 0 0 .73 1.1 1.2 1.2 0 0 0 1.32-.24l.04-.04a1.45 1.45 0 1 1 2.05 2.05l-.04.04a1.2 1.2 0 0 0-.24 1.32v.06a1.2 1.2 0 0 0 1.1.73h.11a1.45 1.45 0 0 1 0 2.9h-.06a1.2 1.2 0 0 0-1.1.73Z" />
  </Svg>
);

/** 关闭 */
export const IconClose = (p: IconProps) => (
  <Svg {...p}>
    <path d="M4 4l8 8M12 4l-8 8" />
  </Svg>
);

/** 上传（箭头向上，落到线） */
export const IconUpload = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 10.5V2.6M8 2.6 5 5.6M8 2.6l3 3" />
    <path d="M2.8 10.6v1.9c0 .5.4.9.9.9h8.6c.5 0 .9-.4.9-.9v-1.9" />
  </Svg>
);

/** 下载 */
export const IconDownload = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 2.6v7.9M8 10.5 5 7.5M8 10.5l3-3" />
    <path d="M2.8 10.6v1.9c0 .5.4.9.9.9h8.6c.5 0 .9-.4.9-.9v-1.9" />
  </Svg>
);

/** 复制 */
export const IconCopy = (p: IconProps) => (
  <Svg {...p}>
    <rect x="5.4" y="5.4" width="8" height="8" rx="1.4" />
    <path d="M10.6 5.4V4.2c0-.6-.5-1.1-1.1-1.1H4.2c-.6 0-1.1.5-1.1 1.1v5.3c0 .6.5 1.1 1.1 1.1h1.2" />
  </Svg>
);

/** 粘贴 */
export const IconPaste = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6 2.6h4v1.6a.8.8 0 0 1-.8.8H6.8a.8.8 0 0 1-.8-.8V2.6Z" />
    <path d="M6 3.4H4.4c-.6 0-1.1.5-1.1 1.1v7.4c0 .6.5 1.1 1.1 1.1h7.2c.6 0 1.1-.5 1.1-1.1V4.5c0-.6-.5-1.1-1.1-1.1H10" />
  </Svg>
);

/** 重命名 */
export const IconPencil = (p: IconProps) => (
  <Svg {...p}>
    <path d="M10.6 2.9a1.4 1.4 0 0 1 2 2l-6.4 6.4-2.6.6.6-2.6 6.4-6.4Z" />
  </Svg>
);

/** 删除 */
export const IconTrash = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.8 4.4h10.4M6.4 4.4V3c0-.4.3-.7.7-.7h1.8c.4 0 .7.3.7.7v1.4" />
    <path d="M4.3 4.4l.6 8.1c0 .5.4.9.9.9h4.4c.5 0 .9-.4.9-.9l.6-8.1" />
    <path d="M6.6 6.8v4.2M9.4 6.8v4.2" />
  </Svg>
);

/** 主机 / 服务器 */
export const IconServer = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2.4" y="2.6" width="11.2" height="4.4" rx="1.2" />
    <rect x="2.4" y="9" width="11.2" height="4.4" rx="1.2" />
    <path d="M5 4.8h.01M5 11.2h.01" />
  </Svg>
);

/** 终端 */
export const IconTerminal = (p: IconProps) => (
  <Svg {...p}>
    <rect x="1.9" y="2.9" width="12.2" height="10.2" rx="1.6" />
    <path d="M4.6 6.4 6.6 8l-2 1.6M8.4 10h3" />
  </Svg>
);

/** 文件面板 */
export const IconFolder = (p: IconProps) => (
  <Svg {...p}>
    <path d="M1.8 4.2c0-.6.5-1.1 1.1-1.1h2.7l1.4 1.5h5.1c.6 0 1.1.5 1.1 1.1v5.9c0 .6-.5 1.1-1.1 1.1H2.9c-.6 0-1.1-.5-1.1-1.1V4.2Z" />
  </Svg>
);

/** 更多 / 省略号 */
export const IconMore = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3.6 8h.01M8 8h.01M12.4 8h.01" strokeWidth={2.2} />
  </Svg>
);

/** 密码可见 */
export const IconEye = (p: IconProps) => (
  <Svg {...p}>
    <path d="M1.6 8S3.9 3.9 8 3.9 14.4 8 14.4 8 12.1 12.1 8 12.1 1.6 8 1.6 8Z" />
    <circle cx="8" cy="8" r="1.9" />
  </Svg>
);

/** 密码隐藏 */
export const IconEyeOff = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6.3 4.2A6.6 6.6 0 0 1 8 3.9c4.1 0 6.4 4.1 6.4 4.1a11 11 0 0 1-1.7 2.3" />
    <path d="M10 10.9a6 6 0 0 1-2 .5C3.9 11.4 1.6 8 1.6 8a11.6 11.6 0 0 1 2.6-2.9" />
    <path d="M2.4 2.4l11.2 11.2" />
  </Svg>
);

/** 锁 */
export const IconLock = (p: IconProps) => (
  <Svg {...p}>
    <rect x="3.3" y="7" width="9.4" height="6.4" rx="1.4" />
    <path d="M5.6 7V5.2a2.4 2.4 0 0 1 4.8 0V7" />
  </Svg>
);

/** 成功 */
export const IconCheck = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3 8.4l3.2 3.2L13 4.8" />
  </Svg>
);

/** 警告 / 失败 */
export const IconAlert = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 2.6 14.2 13H1.8L8 2.6Z" />
    <path d="M8 6.6v3M8 11.2h.01" />
  </Svg>
);

/** 测试连接（插头） */
export const IconPlug = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6 2.6v3M10 2.6v3" />
    <path d="M4.4 5.6h7.2v1.7a3.6 3.6 0 0 1-3.6 3.6 3.6 3.6 0 0 1-3.6-3.6V5.6Z" />
    <path d="M8 10.9v2.5" />
  </Svg>
);

/** 双向传输（工具条提示用） */
export const IconSwap = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.8 6.2h10.4M10.4 3.4l2.8 2.8-2.8 2.8" />
    <path d="M13.2 9.8H2.8M5.6 7l-2.8 2.8 2.8 2.8" />
  </Svg>
);
/* ---------------------------------------------------------------- 视图切换 */

/** 详细信息：三行带短横线的列表 */
export const IconDetails = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2 3.6h12M2 8h12M2 12.4h12" />
    <path d="M4.6 3.6v0M4.6 8v0M4.6 12.4v0" strokeWidth={2.2} />
  </Svg>
);

/** 大图标：四宫格 */
export const IconGrid = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2" y="2" width="5" height="5" rx="1.2" />
    <rect x="9" y="2" width="5" height="5" rx="1.2" />
    <rect x="2" y="9" width="5" height="5" rx="1.2" />
    <rect x="9" y="9" width="5" height="5" rx="1.2" />
  </Svg>
);

/** 列表：点 + 横线 */
export const IconList = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="3.2" cy="4" r="0.9" fill="currentColor" stroke="none" />
    <circle cx="3.2" cy="8" r="0.9" fill="currentColor" stroke="none" />
    <circle cx="3.2" cy="12" r="0.9" fill="currentColor" stroke="none" />
    <path d="M6.4 4h7.4M6.4 8h7.4M6.4 12h7.4" />
  </Svg>
);

/** 桌面 / 显示器：VNC 标签用 */
export const IconDesktop = (p: IconProps) => (
  <Svg {...p}>
    <rect x="1.8" y="2.6" width="12.4" height="8.4" rx="1.4" />
    <path d="M5.6 13.6h4.8M8 11v2.6" />
  </Svg>
);

/** 网络文件夹：FTP 标签用 */
export const IconCloudFolder = (p: IconProps) => (
  <Svg {...p}>
    <path d="M1.8 4.4c0-.6.5-1.1 1.1-1.1h2.7l1.2 1.4h5.3c.6 0 1.1.5 1.1 1.1v5.6c0 .6-.5 1.1-1.1 1.1H2.9c-.6 0-1.1-.5-1.1-1.1V4.4Z" />
  </Svg>
);


/** 自动换行：折返箭头 */
export const IconWrap = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.5 4h11M2.5 8h7.5a2.2 2.2 0 1 1 0 4.4H8" />
    <path d="M9.6 10.4 7.8 12.4l1.8 2" />
    <path d="M2.5 12.4h3.2" />
  </Svg>
);

/** 跳板机：两个环相连 */
export const IconLink = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6.4 9.6a2.6 2.6 0 0 0 3.7 0l2-2a2.6 2.6 0 0 0-3.7-3.7l-1 1" />
    <path d="M9.6 6.4a2.6 2.6 0 0 0-3.7 0l-2 2a2.6 2.6 0 0 0 3.7 3.7l1-1" />
  </Svg>
);

/** SFTP / 文件传输：上下两个箭头 */
export const IconTransfer = (p: IconProps) => (
  <Svg {...p}>
    <path d="M5 9.5V3.2M5 3.2 3 5.2M5 3.2l2 2" />
    <path d="M11 6.5v6.3M11 12.8l2-2M11 12.8l-2-2" />
  </Svg>
);

/** 命令面板：键盘 */
export const IconKeyboard = (p: IconProps) => (
  <Svg {...p}>
    <rect x="1.6" y="4" width="12.8" height="8" rx="1.6" />
    <path d="M4.2 6.6h0M6.6 6.6h0M9 6.6h0M11.4 6.6h0M4.2 9.4h7.2" />
  </Svg>
);

/** 过滤 / 漏斗 */
export const IconFilter = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.4 3.4h11.2l-4.3 5v4.4l-2.6 1.2V8.4L2.4 3.4Z" />
  </Svg>
);

/** 全屏 */
export const IconExpand = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6 2.4H2.4V6M10 2.4h3.6V6M6 13.6H2.4V10M10 13.6h3.6V10" />
  </Svg>
);

/** 搜索：放大镜 */
export const IconSearch = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="7" cy="7" r="4.2" />
    <path d="M10.2 10.2 13.6 13.6" />
  </Svg>
);

/** 剪贴板：远程桌面同步用 */
export const IconClipboard = (p: IconProps) => (
  <Svg {...p}>
    <rect x="4.2" y="3.4" width="7.6" height="10.2" rx="1.5" />
    <path d="M6.4 3.4V2.8a1 1 0 0 1 1-1h1.2a1 1 0 0 1 1 1v.6" />
    <path d="M6.6 7h3M6.6 9.6h2" />
  </Svg>
);

/** 侧栏：用来做折叠开关 */
export const IconSidebar = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2.4" y="3.2" width="11.2" height="9.6" rx="1.6" />
    <path d="M6.6 3.2v9.6" />
  </Svg>
);

/** 源码视图（渲染视图的反面） */
export const IconCode = (p: IconProps) => (
  <Svg {...p}>
    <path d="M5.8 4.6 2.6 8l3.2 3.4M10.2 4.6 13.4 8l-3.2 3.4" />
  </Svg>
);

/** 时钟：定时巡检 */
export const IconClock = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="8" cy="8" r="6.2" />
    <path d="M8 4.6V8l2.4 1.6" />
  </Svg>
);

/** 普通文件：二进制/无明显类型时占位 */
export const IconFile = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8.6 1.8H4.2a1.4 1.4 0 0 0-1.4 1.4v9.6a1.4 1.4 0 0 0 1.4 1.4h7.6a1.4 1.4 0 0 0 1.4-1.4V6.4z" />
    <path d="M8.6 1.8v4.6h4.6" />
  </Svg>
);

/** 音频文件 */
export const IconMusic = (p: IconProps) => (
  <Svg {...p}>
    <path d="M6 11.2V4.2l6-1.4v7" />
    <circle cx="4.4" cy="11.6" r="1.8" />
    <circle cx="10.4" cy="10.2" r="1.8" />
  </Svg>
);

/** 视频文件 */
export const IconVideo = (p: IconProps) => (
  <Svg {...p}>
    <rect x="1.8" y="4" width="8.6" height="8" rx="1.4" />
    <path d="M10.4 7.4 14 5.2v5.6l-3.6-2.2z" />
  </Svg>
);

/** 放大 / 缩小：图片预览用 */
export const IconZoomIn = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="7" cy="7" r="4.4" />
    <path d="M10.4 10.4 14 14M5.2 7h3.6M7 5.2v3.6" />
  </Svg>
);

export const IconZoomOut = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="7" cy="7" r="4.4" />
    <path d="M10.4 10.4 14 14M5.2 7h3.6" />
  </Svg>
);

/** 活动 / 心跳：运维工具入口 */
export const IconActivity = (p: IconProps) => (
  <Svg {...p}>
    <path d="M1.6 8.6h3L6.2 4l3 8 1.6-3.4h3.6" />
  </Svg>
);

/** 钥匙：SSH 密钥管理 */
export const IconKey = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="5" cy="8" r="2.6" />
    <path d="M7.6 8H14M12 8v2M10 8v1.6" />
  </Svg>
);

/** 播放：批量执行 */
export const IconPlay = (p: IconProps) => (
  <Svg {...p}>
    <path d="M4.6 3.4 12.4 8l-7.8 4.6z" />
  </Svg>
);

/** 电源：断开连接 */
export const IconPower = (p: IconProps) => (
  <Svg {...p}>
    <path d="M12 2.5v9.5" />
    <path d="M18.36 6.64a9 9 0 1 1-12.73 0" />
  </Svg>
);

/** 归档：压缩包 */
export const IconArchive = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2.6" y="3" width="10.8" height="10" rx="1.4" />
    <path d="M2.6 6.2h10.8" />
    <path d="M7 3v1.2M9 4.4v1.2M7 6.8v1.2M9 8.2v1.2M8 10.2v2" />
  </Svg>
);

/** 解包：归档中取出 */
export const IconExtract = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2.4" y="4.6" width="11.2" height="8.6" rx="1.4" />
    <path d="M2.4 4.6 4 2.8h8l1.6 1.8" />
    <path d="M8 10.4V6.6M6.4 8.2 8 6.6l1.6 1.6" />
  </Svg>
);

/** 齿轮：属性 / 设置 */
export const IconGear = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="8" cy="8" r="2.1" />
    <path d="M8 1.9v1.5M8 12.6v1.5M1.9 8h1.5M12.6 8h1.5M3.7 3.7l1.1 1.1M11.2 11.2l1.1 1.1M12.3 3.7l-1.1 1.1M4.8 11.2l-1.1 1.1" />
  </Svg>
);

/** 星标：收藏路径 */
export const IconStar = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 2.3l1.7 3.6 3.9.5-2.9 2.7.7 3.9L8 11.2l-3.4 1.8.7-3.9L2.4 6.4l3.9-.5L8 2.3Z" />
  </Svg>
);

/** 智能助手的星芒 */
export const IconSpark = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 2.2l1.1 3.1 3.1 1.1-3.1 1.1L8 10.6 6.9 7.5 3.8 6.4l3.1-1.1L8 2.2Z" />
    <path d="M12.4 10.6l.5 1.3 1.3.5-1.3.5-.5 1.3-.5-1.3-1.3-.5 1.3-.5.5-1.3Z" />
  </Svg>
);

/** 分屏：左右两栏 */
export const IconColumns = (p: IconProps) => (
  <Svg {...p}>
    <rect x="2.2" y="3" width="11.6" height="10" rx="1.4" />
    <path d="M8 3v10" />
  </Svg>
);
