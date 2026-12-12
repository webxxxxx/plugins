import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { FALLBACK_ICON_PATHS, ICON_PATHS } from "./icon-paths.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'name',
	'label',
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

var root = $.from_svg(`<path></path>`);
var root_1 = $.from_svg(`<svg></svg>`);

export default function Icon($$anchor, $$props) {
	$.push($$props, true);

	// 路径表与 Canvas 节点共用（见 icon-paths.ts）。
	let name = $.prop($$props, 'name', 3, ""),
		rest = $.rest_props($$props, rest_excludes);

	/** 图标名（check/close/plus/minus/star/search/info/warning/user/mail/arrowRight/calendar/clock/inbox）。 */
	/** 读屏名；不给时用 name。装饰性图标请把 aria-hidden 交给 @accessibility.hidden。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const paths = $.derived(() => ICON_PATHS[name()] ?? FALLBACK_ICON_PATHS);

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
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
	));

	var svg = root_1();

	$.attribute_effect(
		svg,
		($0) => ({
			...rest,
			class: 'wx-icon',
			viewBox: '0 0 24 24',
			fill: 'none',
			stroke: 'currentColor',
			'stroke-width': '1.7',
			'stroke-linecap': 'round',
			'stroke-linejoin': 'round',
			role: 'img',
			'aria-label': $$props.label ?? name(),
			'data-icon': name(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-70rych'
	);

	$.each(svg, 20, () => $.get(paths), (path) => path, ($$anchor, path) => {
		var path_1 = root();

		$.template_effect(() => $.set_attribute(path_1, 'd', path));
		$.append($$anchor, path_1);
	});

	$.reset(svg);
	$.append($$anchor, svg);
	$.pop();
}
