// DSH Deck 同款中文提示词模板（从 dsh-mattpocock-skills-deck 提取，改动时保持逐字一致）。

export const DECK_PROMPTS = {
  "tpl.implement": "/implement\n{url}\n\n按 /implement 技能实施这张票。\n\n从第一性原理出发。\n\n## 读现状\n- [ ] 已认领？若未认领，先认领。\n- [ ] 把这张票读全（正文 / 评论 / 验收判据 / 父子与阻塞边），确认要交付什么；有歧义先问用户。\n- [ ] 有未关闭的前置票就先做前置，或写明为什么可以并行。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；做完了就关闭，没做完写明缺什么。\n- [ ] 如果这张票属于某张规格 issue，且它是最后一张实施 issue，提醒用户回到规格详情点「完成」做收口核对。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.diagnose": "/triage\n{url}\n\n从第一性原理出发。\n\n按 /triage 技能诊断这张 issue；诊断不等于修复，只弄清问题与分流：不改业务代码、不开始实施。\n\n## 先核对是否已有实施\n- [ ] 先看正文、评论与已有记录里有没有实施痕迹：验收标准全部满足的，按 /triage 处理“已实现”票的规则收口，不要重复实施；只做了一半的，写明还缺什么再继续诊断；没有实施记录的，按正常诊断走。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；结尾用提问格式收尾：有待维护者拍板的事，有几个就问几个，写成❓ Q1、Q2、Q3，逐个给推荐答案（➡️），等回复再动。\n- [ ] 说明回复后你准备执行什么标签动作；没有待拍板的问题时，写明这张票已转到哪个终态。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.fix": "/implement\n{url}\n\n从第一性原理出发。\n\n按 /implement 技能修复这个 bug。\n\n## 读现状\n- [ ] 已认领？若未认领，先认领。\n- [ ] 把这张票读全（正文 / 评论 / 标签 / 认领 / 父子与阻塞边），确认现象与验收标准。\n- [ ] 若还挂着 needs-triage，说明还没分流，先走完诊断再回来修。\n- [ ] 若复现不稳定、根因不明，先按 /diagnosing-bugs 技能定位根因，再回来修。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；做完了就关闭，没做完写明缺什么。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.discuss": "/wayfinder\n{url}\n\n从第一性原理出发。\n\n请按 wayfinder 技能推进这张票。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；没做完的写明下一步。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.execute": "/wayfinder\n{url}\n\n从第一性原理出发。\n\n请按 wayfinder 技能推进这张票。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；没做完的写明下一步。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.research": "/wayfinder\n{url}\n\n从第一性原理出发。\n\n请按 wayfinder 技能推进这张票。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；没做完的写明下一步。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.prototype": "/wayfinder\n{url}\n\n从第一性原理出发。\n\n请按 wayfinder 技能推进这张票。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 定版与移交\n- [ ] 把定版写进本票正文，让后人能打开同一版：产物在哪，用什么区分这一版和其他版本（提交号、分支名或文件名），当时看的是哪个变体或哪组演示参数。有变体或演示参数的一并写下，没有就不写。\n- [ ] 写清什么算数：已点头的界面、状态与交互逐条列出；没被选中的备选明确写成不算数。下游只照列出的部分做。\n- [ ] 写下照做标准与复核人：实施时对照哪几个界面或状态、什么算还原；由当初点头这一版的人复核。这是给下游写规格与实施票的移交要求，不是本票要交的验收证据。\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文；没做完的写明下一步。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.takeover": "/triage\n{url}\n\n从第一性原理出发。\n\n这张票停在 ready-for-human：有一块必须由人亲自做的部分。先复核这个判定，再决定继续交给用户、改判，还是按已完成收口；用户必须亲自做的部分留给用户，其余由你完成，不要替他做。\n\n## 读现状\n- [ ] 读全这张票（正文、评论、标签、认领、父子与阻塞边），确认它仍然开放、标签仍是 ready-for-human。\n- [ ] 先核对人那部分是否已经做完：票里已有验收记录且满足验收标准的，按 /triage 处理“已实现”票的规则核对后关票；只做了一半的，写明还缺什么；没有记录的，继续往下。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 判断人工档位\n- [ ] 复核这个判定属于哪一类：判断类决策 / 外部访问权限（账号、设备或第三方系统）/ 设计决策 / 需人工测试。\n- [ ] 判定成立 → 把这一类写进正文，说明 AI 不代劳的原因；判定不成立 → 按 /triage 的技能规则在正文写明改判依据、建议转回（通常回 needs-triage 重新分流），等维护者确认后再改标签。\n\n## 交给用户的清单\n- [ ] 只列用户必须亲自执行的部分：步骤、每步怎么验证、哪些不在范围内、做完后在票里回什么。\n- [ ] 把清单写进票里（正文或评论），不要只留在会话：下一个会话要能只凭票面开工。\n- [ ] 写清你之后怎么验收：用户回的结果对照哪条验收标准，不满足时差在哪。\n- [ ] 需要用户亲自执行的步骤较多或涉及外部系统时，用 /wizard 生成一份手把手清单。\n\n## 收尾\n- [ ] 用户还没做：保持 ready-for-human，把真实状态、清单位置、等待项写进正文。\n- [ ] 用户已确认做完：对照验收标准核对，回写事实（凭据位置 / URL / 数据形状，不要只写「已完成」）；满足就按 /triage 规则关票，不满足就写明差在哪、继续等或改判。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.supplement": "/triage\n{url}\n\n这张票停在 needs-info：缺关键信息，还不能开工。能自己补的先补齐，只能问人的按可直接回答的形式问出来；本会话不实施、不改代码、不关票。\n\n## 读现状\n- [ ] 读全该 issue（正文、评论、标签、认领、阻塞关系），核对报告人是否已经答复过：答了并覆盖缺口的，按 /triage 的 needs-info 回流规则核对后转回 needs-triage，不重复提问；没答全的，只追缺口。\n- [ ] 把缺口逐条列出来：缺什么、卡住哪一步、谁手上可能有（报告人 / 仓内既有记录 / 外部系统）。\n\n## 调查（建议先查后问）\n- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。\n- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。\n- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。\n- [ ] 提问前用一句话说明已查阅范围。\n\n## 已确认事项\n- [ ] 将已确认的事项逐条写进正文，避免重复检索评论。\n- [ ] 往票里写内容时带上 triage 声明：> *This was generated by AI during triage.*\n\n## 问清楚（逐条可直接回答）\n- [ ] 每次仅提出最阻塞的一两个问题，明确缺失项（日志片段 / 复现步骤 / 期望结果）以及拿到后能推进哪一步。\n- [ ] 每个问题给出可直接回答的形式：指定粘贴片段、截图范围、二选一、填空；不提开放式问题。\n- [ ] 答案在当前维护者手上就当场问；在报告人或外部人手上，把问题写成一条票内评论（带上面的声明），并写明等谁回。\n- [ ] 每个问题需要从第一性原理出发，通过对抗式审查：这个问题真的必须问吗？答案能不能从票里、仓里或外部系统自己查出来。\n\n## 收尾\n- [ ] 本会话内拿到答复：核对答复覆盖了哪些缺口；答全了就转回 needs-triage 继续分流，没答全就只追问缺口、仍缺的保持 needs-info。\n- [ ] 答复还没到：保持 needs-info，把「缺失项、已提问题、等待对象」写进正文。\n- [ ] 等待期间：不实施、不修改代码、不关闭该 issue。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "fixate": "告一段落。暂停推进，执行「思维对齐 · 成果沉淀」，从第一性原理出发：\n\n## 沉淀\n- [ ] 全量复述：把我从会话开始到现在、我问过你并得到明确回答的内容，按五类逐条列出（每条 = 我问的问题 → 你的回答）：目的地 / 约束与偏好 / 已确认的决定 / 待决问题 / 雾区（隐约可见但还不清晰）\n- [ ] 不压缩、不合并——宁可啰嗦不可省略；一次全部列完，不分批\n- [ ] 每条标注出处：我的问题（短句）+ 你的原话关键短句（≤50 字，超出以省略号截断）+ 上下文提示（如主题/轮次），让我知道它来自哪\n\n## 可疑遗漏\n- [ ] 单列一节「可疑遗漏」：\n  - [ ] 我问过、你已回答、但我未纳入上面清单的（第一优先级——防我漏记你已答的内容）\n  - [ ] 你提过、但我判断与主线无关 / 太模糊 / 属执行细节而未纳入的\n  - [ ] 每条写明我当时的判断理由，由你裁决纳入或放弃\n\n## 核对\n- [ ] 列完（含「可疑遗漏」）后停下，等我逐条核对；我确认或修正后，你再执行落盘\n\n## 落盘\n- [ ] 有明确对应 ticket（票）→ 全部成果写入该 ticket 正文的「## 对齐成果」节（新增或并入，含日期）；不写 map（地图）正文——map 是索引，成果归 ticket\n- [ ] 无对应 ticket、但属于某 map → 写入 alignment note（对齐记录）`.scratch/alignment/<ts>-<短标题>.md`（相对当前工作目录；短标题 ≤10 字，用连字符或下划线代替空格），并在该 map 的 Notes 追加一行指针（路径 + 日期）\n- [ ] 无 ticket 也无 map → 写入对齐记录文件，并告诉我完整路径；建图/建票时由接手会话搬入对应 ticket\n- [ ] 属 map 层面的条目（如目的地/雾区调整）→ 照写进所选位置，条目末尾标注「map 层面，随建图搬入」\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "tpl.handoff1": "/handoff 把当前会话生成交接文档，写到 .scratch/handoff/{ts}-<短标题>.md（相对当前工作目录）。<短标题> 是你给这次交接起的一个简短标题（中文 ≤10 字 / 英文 ≤20 字符，跟随当前会话语言，用连字符或下划线代替空格），让人一眼认出这是哪件事的交接。\n\n交接文档是给一个没有本次会话记忆的 agent 接手的——请站在它的视角，确保它能凭文档无缝继续，而不是靠猜或回翻本次会话。从第一性原理出发。",
  "mapExecute": "从第一性原理出发。\n\n请按 wayfinder 技能推进这张 map。\n\n## 开工\n- [ ] 可接 issue 以逐张读回为准：先读 open sub-issue 的认领人、以及它被哪些 issue 阻塞，按技能定义的 frontier 自己算一遍，再读候选 issue 的正文。\n- [ ] 开工先看 deck 后端能力：写不了就只做只读的活，把结论和下一步交回本人。\n- [ ] 可接 issue 为空时说明原因后停；如果剩下的还只是 fog、但你能把它写成 issue，就先建 issue、写明它被哪些 issue 阻塞，再停。\n\n## 推进\n- [ ] 技能默认按顺序取第一张可接 issue；这次按能解锁最多下游 issue 的排，仍并列按 issue 号从小到大。\n- [ ] 需要本人拍板时，把选项、各自代价和建议写进那张 issue 的评论，再在回复里说一遍；问完停下。\n\n## 关 issue\n- [ ] 结论先落 issue：决策写 issue 的 resolution comment，研究结论写 research/ 新笔记。写回 map 的 Decisions so far 前重读正文（别的会话可能刚改过），只追加一行「issue 标题（链接）：结论」。\n- [ ] 写回被拒（工具提示正文已被改）时，重读最新正文，把你那一行并进去再写，保留别人刚写的部分。\n- [ ] 写完读回核对四项：issue 里的问题被正面回答、结论有据可查（文件路径、命令输出或实测结果）、该建的 issue 已建好且写明被哪些 issue 阻塞、Not yet specified 已按本次发现增减（毕业的移出、新 fog 补上）。四项齐了才关 issue。\n\n## 收尾\n- [ ] 没做成决策时，把停点写进那张 issue 的评论：等本人拍板、等外部资源，还是写不进去；并在回复里说清下次从哪张 issue 读起。\n- [ ] sub-issue 全部关闭后，提醒本人点详情页的「完成」做最终核对；地图算不算走完由那次核对宣布，你只报告停在哪一步。\n- [ ] 回复里用三句话报告：推进了哪张 issue、结论放在哪、下一步由谁做什么。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "mapInspect": "从第一性原理出发。\n\n## 目标 map\n- 编号：#{n}\n- 标题：{title}\n- 链接：{url}\n\n该 map 在面板中显示为 0/0（无子议题），这不正常——按 wayfinder 规则，有规划的 map 应通过子议题推进，0/0 通常意味着创建时子议题没有以本后端的原生父子关系正确关联到该 map。\n\n请按 wayfinder 技能排查并修复关联（遵循其规则）：\n\n## 排查\n- [ ] 加载 wayfinder 技能（如未加载），结合该 map 的 Destination / Notes 回顾本应有哪些子议题\n- [ ] 在当前后端中核对这些子议题是否已存在但未成为该 map 的真正子议题（面板计数仍 0/0、详情未展示）\n\n## 修复\n- [ ] 先读回该 map 的正文（里面必须保留 `## Destination` 一节），再按本后端声明的关联方式把子议题建成该 map 的子议题：{subIssue}\n- [ ] 若子议题尚未创建，按原规划创建后，用同一种关联方式补建\n- [ ] 修复后按上面的校验方式核对子议题数量与预期一致，并确认面板中该 map 的计数不再是 0/0，详情页能看到完整子议题列表且阻塞关系正确\n\n## 收尾\n- [ ] 结束前把这张票的真实状态写进正文\n- [ ] 校验子议题数与面板计数一致，且不再为 0/0\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "complete": "/wayfinder\n{url}\n\n从第一性原理出发。\n\n## 完成核对\n按 wayfinder 技能要求，确认这张探索地图的探索任务已经真正完成。当前进度 {closed}/{total}，不要只信数字。\n- [ ] 先读一遍 map 正文里已经记下的进度（尤其是「交棒」那几行），后面的每一步都先看是否已经做完；做完的跳过，不要重复提醒。\n\n## 先判断：探索结论需不需要接着做\n- [ ] 需要接着做：要改代码、改流程、改文档，或者要拆成能做的活 → 走下面的「交棒」。\n- [ ] 不需要接着做：结论就是最终决定（决定不做某项工作、认出某件事不必做），或者改动已经在这张 map 里做完了 → 不生成规格、也不拆任何 ticket：把结论与依据写进 map 正文（新开一节「## 探索结论」；既有决定仍只住在 decision ticket 里，正文只放一行指向对应的 decision ticket），告诉用户这张 map 到此结束，在 map 上留一条总结评论（结论与依据），然后按 wayfinder 技能规则关闭这张 map；这一种情况走完就结束，不要再提 /to-spec 与 /to-tickets。\n- [ ] 两种都有：一部分要施工、一部分只是决定 → 分开处理，施工部分走「交棒」，决定部分写进正文。\n- [ ] 核对不通过（还有未决事项）→ 告诉用户还差什么，回到这张 map 继续做，不要收尾关闭。\n\n## 交棒（只在需要接着做时走；每一步都记进这张 map 的正文，避免会话中断后接不上）\n- [ ] 确认探索完成、没有待决事项后，提醒用户手动执行一次 /to-spec，把地图结论生成规格 issue。\n- [ ] 在 map 正文记下「/to-spec：待生成」；用户回复规格 issue 编号后，改成已生成并写编号。\n- [ ] 规格 issue 明确生成后，提醒用户手动执行一次 /to-tickets，把规格 issue 拆成实施 issue。\n- [ ] 在 map 正文记下拆分结果；两个交接都完成后，按 wayfinder 技能规则收尾关闭这张地图。\n\n## 收尾\n- [ ] 结束前把这次核对与交接的结论写进 map 正文；状态与实际不符（漏关 / 误开）就据实写清楚。\n- [ ] 关闭前确认 map 上有一条总结评论（结论与交接结果），没有就补上；关闭后把结果告诉用户。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "specExecute": "/implement-spec\n{url}\n\n从第一性原理出发。\n\n按 /implement-spec 技能把这张规格实现完。\n\n## 降级路线（技能前提不成立时）\n- [ ] 开工先验证：当前目录在 git 仓库内且有提交。之后建不出技能要的工作树，也切到这条路线。\n- [ ] 默认串行：一次一个实现者子代理，每次都用全新上下文的子代理、不要 fork 当前对话；地基票（类型、数据层、共享组件）先做，该票验证通过并关票后再起下一个。\n- [ ] 两张票的文件不重叠才并发：子代理只改本票文件、只跑本票单测；构建、代码生成、全量测试与共享清单、索引文件的改动由你串行做。\n- [ ] 提交与评审基线：git 可用、只是工作树建不出 → 集成分支按技能建，每票完成后由你在分支上串行提交，只暂存本票改动的路径；没有 git → 动手前把仓库复制到仓库外临时目录，收尾用 diff 作评审与回退依据，票里写「未提交」。\n- [ ] 全部票关完后跑一次全量验证；交付时说明降级原因与验证结果。\n\n## 收尾\n- [ ] 每完成一张实施 issue，如实更新它的状态与正文。\n- [ ] 全部实施 issue 关闭后，提醒用户点规格详情页的「完成」按钮做收口核对（不是自动关闭）。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "specComplete": "从第一性原理出发。\n\n这张规格 issue（{url}）下面的实施 issue 已经全部关闭（{closed}/{total}）。这只是触发条件，不是完成证据。\n\n你的产出只有两样：一段收尾评论、一次关闭。评论要能让没参加这次会话的人独立复核下面四件事；缺任何一件，都不关闭：\n① 规格承诺的内容真的实现：逐条用户故事都有对应的实现或测试，以「不做」「重复」削减的已经用户确认；\n② 这批改动已经进入仓库长期保留的那条分支：合并提交、压缩提交都算；没有远端时以本地长期分支为准，没有版本库时以当前工作区为准；\n③ 在评论写下的那个提交上，仓库检查可复现地全绿；\n④ 遗留都已处置：待定事项、未提交改动、临时工作区与临时文件、未合并分支里的独有提交。\n没有把握就不关：误关之后只能由人手动纠正。做不到上面任何一条，就把缺口、下一步和由谁做交给用户。\n\n## 一、取证据\n- [ ] 确定这批改动在哪：分支、工作区副本、提交。改动散在几处的，合到同一条分支再核对；合并时出现冲突，就是对应票没有真正落地，查清再解，不凭猜测。\n- [ ] 确认当前后端与仓库：本地 Markdown（markdown）/ github / gitlab、仓库地址、写权限；再读仓库说明与近期同类规格的收尾记录，确定交付惯例（用 PR/MR 还是直接推送）、仓库说明指定的平台工具与远端是否可用。后端报告写权限为只读时，评论与关闭都写不进去：不关闭，交回用户。\n- [ ] 找不到改动、或改动只在临时目录里：问用户，不假定已交付；读不到分支或 PR/MR 状态：不关闭，交回用户。\n\n## 二、核对\n- [ ] 逐张打开实施 issue，对照验收判据看代码、测试或运行结果；只看关闭状态和票面自述不算数。\n- [ ] 回到规格正文逐条核对最终代码：每条用户故事都有实现或测试；以「不做」「重复」关闭的票，说明规格承诺如何被满足或缩减，并经用户确认；规格正文没有验收标准的，以实施票判据之和为准，并在评论里写明这个口径。逐票通过不等于规格通过。\n- [ ] 在最终要交付的那份代码上跑仓库规定的检查，记下分支名与提交号；在没含这些改动的主分支、有未提交改动的树、别人的分支上跑出的结果不算数。多张票改同一模块或接口的，合起来再核一次。\n- [ ] 处置遗留：规格正文与评论里的「待定」「后续再说」逐条处理（这次做完、转新票记下票号、用户确认不做），结果写回规格正文原处；未提交改动确认归属，不属于这次的交给用户；实施工作区副本、已合并的临时分支、临时文件清理掉，未合并的分支保留并把独有的提交列给用户；丢弃任何改动前先征得同意。\n- [ ] 发现遗漏、未完成，或判据缺失、写错：不关闭，把缺什么、影响哪条规格承诺告诉用户，与用户商量重开相关实施 issue、新建 issue 承接、或确认缩减范围；按用户决定执行并记下票号。不替用户编造确认，不自行放宽判据。\n\n## 三、交付\n- [ ] 仓库用 PR/MR 交付：有 PR/MR 就核对状态，没有就建，草稿改为可评审；标题用一句话说清交付了什么、引用规格与实施票，正文用 /pr 技能写。等合入长期分支后再继续；需要人合并就停下，把链接与结论交给用户，说明合并后再关闭。未经用户当场授权，不替人合并。\n- [ ] 仓库直接推送，或后端是本地 Markdown（deck 这一侧不知道代码平台），或改动本来就在长期分支的主工作区、没有独立工作树：确认这次改动都已提交、已在长期分支上；还没提交的，只提交这次动过的路径并推送，提交信息按仓库规范写；没有远端时以本地长期分支为交付，并在评论里注明未推送。仓库说明要求 PR/MR 的，按上一条用仓库说明指定的平台工具。\n- [ ] 没有版本库的工作区：没有分支、提交和 PR 可做，以当前工作区文件为交付物，确认改动确实在这里，检查照跑。\n- [ ] 交付尚未完成（PR/MR 没合、分支没进长期分支、没有权限、只合了一部分）：不关闭，写清差哪条、下一步由谁做。交付未完成不重开实施票。\n- [ ] 合入后拉回长期分支的最新提交，在上面重跑一遍检查；这次失败同样按缺口交回用户。合入会带进交叉影响，合入前的绿不能当结论。\n- [ ] PR/MR 正文和提交信息里不写 Closes #<规格号> 这类自动关闭关键词；这张规格的关闭只经 deck_issue_patch。\n\n## 四、关闭\n- [ ] 四件事都成立：用一次 deck_issue_patch 调用同时带 comment 与 close:true。评论按能照着重核的格式写：逐票一行写查了什么（文件、测试名、命令）；逐条用户故事写实现或测试证据；交付证明（分支名与提交号，或 PR/MR 的合并提交与合入提交，或没有版本库的文件清单）；检查命令与结果；遗留事项的新票号。不写「已核对、通过」这类空泛结论。\n- [ ] 关闭前自检：评论里的提交就是跑检查的那棵树，检查结果来自本次会话而不是记忆；对不上就回到核对或交付。\n- [ ] 任何一件不成立：不关闭，按缺口类型写清卡在哪、下一步由谁做。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
  "specSplit": "/to-tickets\n{url}\n\n从第一性原理出发。\n\n按 /to-tickets 技能把这张规格 issue 拆成实施 issue。\n\n## 拆票动作（建票走 deck 工具，不要手写票文件）\n- [ ] 动手前先调用 deck_context 确认当前后端是哪一个，后面的建票都按这个后端走。\n- [ ] 不论哪个后端，实施票一律用 deck_issue_create 发布：传 kind=spec-ticket，parentKey 填这张规格的票号，blockedBy 填它依赖的票号（没有依赖就空着）。\n- [ ] 本地 Markdown 后端不要自己写 .scratch 下的票文件：编号与文件头标记由工具写好落盘，调用时只传标题与正文。\n\n## 拆完之后\n- [ ] 把拆出的实施 issue 数量与编号告诉用户。\n- [ ] 把「已拆成 N 张实施 issue」写进这张规格 issue 的正文，方便下次打开知道进度。\n- [ ] 提醒用户：之后在规格详情里点「执行」逐票推进；全部实施 issue 关闭后点「完成」做收口核对。\n\n## 工具\n- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。\n- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。\n- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。",
};


export function fillPrompt(template, params = {}) {
  return String(template ?? '').replace(/\{(\w+)\}/g, (match, key) =>
    Object.prototype.hasOwnProperty.call(params, key) && params[key] != null
      ? String(params[key])
      : match,
  );
}

export function issueActionKind(issue) {
  const labels = Array.isArray(issue?.labels) ? issue.labels : [];
  const has = (name) => labels.includes(name);
  if (labels.length === 0 || has('needs-triage')) return 'diagnose';
  if (has('ready-for-human')) return 'takeover';
  if (has('needs-info')) return 'supplement';
  if (has('bug')) return 'fix';
  if (has('wayfinder:grilling')) return 'discuss';
  if (has('wayfinder:research')) return 'research';
  if (has('wayfinder:prototype')) return 'prototype';
  if (has('wayfinder:task')) return 'execute';
  if (has('ready-for-agent')) return 'implement';
  return 'execute';
}

export const ISSUE_ACTION_META = {
  diagnose: { label: '诊断', tone: 'amber', tip: '生成分流提示并注入输入框', icon: 'chat' },
  takeover: {
    label: '接手',
    tone: 'purple',
    tip: '注入接手提示：为什么不能委托写进正文，并给出你的实施清单',
    icon: 'play',
  },
  supplement: {
    label: '补充',
    tone: 'purple',
    tip: '注入补充提示：问清缺的关键信息，等你回复后重新分流',
    icon: 'play',
  },
  fix: { label: '修复', tone: 'red', tip: '生成 bug 修复提示并注入输入框', icon: 'hammer' },
  discuss: { label: '讨论', tone: 'orange', tip: '注入 grilling 讨论提示，梳理开放问题', icon: 'chat' },
  research: { label: '研究', tone: 'blue', tip: '注入 research 调研提示，沉淀为文档', icon: 'search' },
  prototype: {
    label: '原型',
    tone: 'orange',
    tip: '注入 prototype 验证提示，快速验证方案',
    icon: 'prototype',
  },
  implement: {
    label: '实施',
    tone: 'blue',
    tip: '按这张票的验收判据实施（注入 /implement 提示词）',
    icon: 'hammer',
  },
  execute: { label: '执行', tone: 'purple', tip: '注入开始提示，从头推进任务', icon: 'play' },
};

const RECOGNIZED_ACTION_LABELS = new Set([
  'needs-triage',
  'ready-for-human',
  'needs-info',
  'bug',
  'wayfinder:grilling',
  'wayfinder:research',
  'wayfinder:prototype',
  'wayfinder:task',
  'ready-for-agent',
]);

/** 没有真实动作标签时，用 DSH 同名的英文标签补出动作含义，避免中文动作标签。 */
export function fallbackLabelFor(issue) {
  const labels = Array.isArray(issue?.labels) ? issue.labels : [];
  if (labels.some((label) => RECOGNIZED_ACTION_LABELS.has(label))) return '';
  return labels.length === 0 ? 'needs-triage' : 'wayfinder:task';
}

export function issueActionMeta(issue) {
  const kind = issueActionKind(issue);
  return { kind, ...ISSUE_ACTION_META[kind] };
}

export function issueUrlFor(issue) {
  const number = issue?.number;
  if (number != null && String(number).trim() !== '') return `#${String(number).trim()}`;
  const key = issue?.slug || issue?.id || '';
  return key ? `#${key}` : '';
}

export function issueActionPrompt(issue) {
  const kind = issueActionKind(issue);
  const key = {
    diagnose: 'tpl.diagnose',
    fix: 'tpl.fix',
    discuss: 'tpl.discuss',
    execute: 'tpl.execute',
    research: 'tpl.research',
    prototype: 'tpl.prototype',
    implement: 'tpl.implement',
    takeover: 'tpl.takeover',
    supplement: 'tpl.supplement',
  }[kind] ?? 'tpl.execute';
  return fillPrompt(DECK_PROMPTS[key], { url: issueUrlFor(issue) });
}

export function mapActionPrompt(effort, view) {
  const tickets = Array.isArray(view?.tickets) ? view.tickets : [];
  const total = tickets.length;
  const closed = tickets.filter((ticket) => ticket.isOpen === false).length;
  const url = view?.map ? `#${effort}` : `#${effort}/spec`;
  if (view?.map) {
    if (total === 0) {
      return `/wayfinder ${url}\n\n${fillPrompt(DECK_PROMPTS.mapInspect, {
        n: effort,
        title: view.title || effort,
        url,
        subIssue: '通过 Tracker 原生的父子关系关联（create 时带 parentKey 或创后 setParent）',
      })}`;
    }
    if (closed === total) {
      return fillPrompt(DECK_PROMPTS.complete, { url, closed, total });
    }
    return `/wayfinder ${url}\n\n${DECK_PROMPTS.mapExecute}`;
  }
  if (view?.spec) {
    if (total === 0) return fillPrompt(DECK_PROMPTS.specSplit, { url });
    if (closed === total) {
      return fillPrompt(DECK_PROMPTS.specComplete, { url, closed, total });
    }
    return fillPrompt(DECK_PROMPTS.specExecute, { url });
  }
  return '';
}

export function fixateText() {
  return DECK_PROMPTS.fixate;
}

export function handoffTimestamp(date = new Date()) {
  const pad = (value, width = 2) => String(value).padStart(width, '0');
  return `${date.getFullYear()}${pad(date.getMonth() + 1)}${pad(date.getDate())}-${pad(
    date.getHours(),
  )}${pad(date.getMinutes())}${pad(date.getSeconds())}-${pad(date.getMilliseconds(), 3)}`;
}

export function handoffText(ts = handoffTimestamp()) {
  return fillPrompt(DECK_PROMPTS['tpl.handoff1'], { ts });
}
