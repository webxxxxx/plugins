import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, lineClampDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'text',
	'variant',
	'weight',
	'ariaLabel',
	'tone',
	'align',
	'verticalAlign',
	'maxLines',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<span><span class="wx-text-content svelte-70o9vf"> </span></span>`);

export default function Text($$anchor, $$props) {
	$.push($$props, true);

	let text = $.prop($$props, 'text', 3, ""),
		variant = $.prop($$props, 'variant', 3, "body"),
		tone = $.prop($$props, 'tone', 3, "default"),
		align = $.prop($$props, 'align', 3, "start"),
		verticalAlign = $.prop($$props, 'verticalAlign', 3, "start"),
		rest = $.rest_props($$props, rest_excludes);

	/** 语义色调：default 继承正文色，其余映射到主题的语义色。 */
	/** 水平对齐。 */
	/** 竖直对齐；需要组件有确定高度（height / minHeight / 容器拉伸）才可见。 */
	/** 最多显示行数；超出用 line-clamp 截断。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const clamp = $.derived(() => lineClampDeclarations($$props.maxLines));

	// 布局/样式分离：weight 是 flex-grow（布局），style 是外观。
	const inlineStyle = $.derived(() => joinDeclarations(styleDeclarationsOf($$props.style), $.get(clamp), $$props.weight !== undefined && Number.isFinite($$props.weight) ? `flex-grow:${$$props.weight}` : ""));

	var span = root();

	$.attribute_effect(
		span,
		($0, $1) => ({
			...rest,
			class: 'wx-text',
			'data-tone': tone(),
			'data-align': align(),
			'data-vertical-align': verticalAlign(),
			style: $0,
			'aria-label': $$props.ariaLabel,
			...$1,
			[$.CLASS]: { 'wx-text-caption': variant() === "caption" }
		}),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					height: $$props.height,
					minWidth: $$props.minWidth,
					minHeight: $$props.minHeight,
					maxWidth: $$props.maxWidth,
					maxHeight: $$props.maxHeight
				}),
				flexItemStyleOf({
					grow: $$props.grow,
					shrink: $$props.shrink,
					basis: $$props.basis,
					alignSelf: $$props.alignSelf,
					order: $$props.order,
					widthPercent: $$props.widthPercent,
					heightPercent: $$props.heightPercent
				})
			),
			() => accessibilityAttributes($$props.a11y)
		],
		void 0,
		void 0,
		'svelte-70o9vf'
	);

	var span_1 = $.child(span);
	var text_1 = $.only_child(span_1, true);

	$.reset(span);
	$.template_effect(($0) => $.set_text(text_1, $0), [() => String(text() ?? "")]);
	$.append($$anchor, span);
	$.pop();
}
