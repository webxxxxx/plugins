import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { mediaEventContext } from "./media.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'src',
	'poster',
	'controls',
	'actions',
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

var root = $.from_html(`<video></video>`);

export default function Video($$anchor, $$props) {
	$.push($$props, true);

	let src = $.prop($$props, 'src', 3, ""),
		controls = $.prop($$props, 'controls', 3, true),
		rest = $.rest_props($$props, rest_excludes);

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

	var video = root();
	var event_handler = (event) => $$props.actions?.play?.(mediaEventContext(event));
	var event_handler_1 = (event) => $$props.actions?.pause?.(mediaEventContext(event));
	var event_handler_2 = (event) => $$props.actions?.ended?.(mediaEventContext(event));

	$.attribute_effect(
		video,
		($0) => ({
			...rest,
			class: 'wx-video',
			src: src(),
			poster: $$props.poster,
			controls: controls(),
			preload: 'metadata',
			playsinline: true,
			style: $.get(inlineStyle),
			...$0,
			onplay: event_handler,
			onpause: event_handler_1,
			onended: event_handler_2
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-4kaf2p'
	);

	$.append($$anchor, video);
	$.pop();
}
