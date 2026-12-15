/**
 * 快捷键速查表。
 *
 * 只做一件事：把散落在各处的键盘/鼠标操作集中列出来。
 * 入口有两个 —— 键盘 `?`（非输入态）和 `Ctrl + /`，侧栏底部也有按钮。
 */
import { IconClose } from "./Icons";
import { useT } from "../i18n";

type Row = { key: string; desc: string };
type Group = { title: string; rows: Row[] };

const GROUPS: Group[] = [
  {
    title: "全局",
    rows: [
      { key: "Ctrl K", desc: "打开命令面板，输入主机名直接跳" },
      { key: "Ctrl N", desc: "新建主机" },
      { key: "Ctrl W", desc: "关闭当前标签" },
      { key: "Ctrl L", desc: "锁屏（立即清掉内存里的会话）" },
      { key: "?", desc: "打开这张速查表" },
    ],
  },
  {
    title: "文件面板",
    rows: [
      { key: "单击", desc: "选中并在右侧预览" },
      { key: "双击", desc: "进入目录 / 用默认方式打开文件" },
      { key: "Ctrl 点击", desc: "多选：加入或移出一项" },
      { key: "Shift 点击", desc: "多选：从上一项连选到这里" },
      { key: "拖到另一栏", desc: "上传 / 下载（目录整棵递归）" },
      { key: "从系统拖入", desc: "上传到远端当前目录" },
      { key: "右键", desc: "复制 / 粘贴 / 重命名 / 删除 / 新建文件夹" },
      { key: "点击路径栏右侧铅笔", desc: "直接手输路径跳转" },
    ],
  },
  {
    title: "终端",
    rows: [
      { key: "Ctrl Shift C", desc: "复制选中内容" },
      { key: "Ctrl Shift V", desc: "粘贴（右键也可）" },
      { key: "Ctrl + / Ctrl -", desc: "调字号" },
    ],
  },
];

export default function Shortcuts({ onClose }: { onClose: () => void }) {
  const t = useT();
  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
      className="modal narrow"
      role="dialog"
      aria-modal="true"
      aria-label={t("快捷键")}
      onMouseDown={(e) => e.stopPropagation()}
    >
        <div className="modal-head">
          <h3>{t("快捷键")}</h3>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            <IconClose />
          </button>
        </div>
        <div className="modal-body">
          {GROUPS.map((g) => (
            <div className="sc-group" key={g.title}>
              <div className="sc-title">{t(g.title)}</div>
              {g.rows.map((r) => (
                <div className="sc-row" key={r.key}>
                  <span className="sc-key mono">{t(r.key)}</span>
                  <span className="sc-desc">{t(r.desc)}</span>
                </div>
              ))}
            </div>
          ))}
          <div className="sc-foot dim">
            {t("记不全没关系：Ctrl K 打开命令面板，输主机名或动作名都能直接跳。")}
          </div>
        </div>
      </div>
    </div>
  );
}