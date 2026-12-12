import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'ratio',
	'direction',
	'start',
	'end',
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

var root = $.from_html(`<div><div class="wx-splitter-pane svelte-1dgreoj"><!></div>  <div class="wx-splitter-divider svelte-1dgreoj" role="separator" aria-valuemin="10" aria-valuemax="90" tabindex="0" data-splitter-divider=""></div> <div class="wx-splitter-pane svelte-1dgreoj"><!></div></div>`);

export default function Splitter($$anchor, $$props) {
	$.push($$props, true);

	let ratio = $.prop($$props, 'ratio', 15, 50),
		direction = $.prop($$props, 'direction', 3, "horizontal"),
		rest = $.rest_props($$props, rest_excludes);

	let wrapper = $.state(void 0);
	let dragging = $.state(false);
	const percent = $.derived(() => Number.isFinite(ratio()) ? Math.min(90, Math.max(10, ratio())) : 50);

	function update(clientX, clientY) {
		if ($.get(wrapper) === undefined) return;

		const rect = $.get(wrapper).getBoundingClientRect();

		const raw = direction() === "horizontal"
			? (clientX - rect.left) / Math.max(1, rect.width) * 100
			: (clientY - rect.top) / Math.max(1, rect.height) * 100;

		ratio(Math.min(90, Math.max(10, Math.round(raw))));
	}

	$.user_effect(() => {
		if (!$.get(dragging)) return;

		const onMove = (event) => update(event.clientX, event.clientY);

		const onUp = () => {
			$.set(dragging, false);
		};

		window.addEventListener("pointermove", onMove);
		window.addEventListener("pointerup", onUp);

		return () => {
			window.removeEventListener("pointermove", onMove);
			window.removeEventListener("pointerup", onUp);
		};
	});

	function onKeydown(event) {
		if (event.key !== "ArrowLeft" && event.key !== "ArrowRight" && event.key !== "ArrowUp" && event.key !== "ArrowDown") return;

		event.preventDefault();

		const delta = event.key === "ArrowLeft" || event.key === "ArrowUp" ? -5 : 5;

		ratio(Math.min(90, Math.max(10, $.get(percent) + delta)));
	}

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

	var div = root();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-splitter',
			'data-direction': direction(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1dgreoj'
	);

	var div_1 = $.child(div);
	let styles;
	var node = $.child(div_1);

	$.snippet(node, () => $$props.start ?? $.noop);
	$.reset(div_1);

	var div_2 = $.sibling(div_1, 2);
	var div_3 = $.sibling(div_2, 2);
	let styles_1;
	var node_1 = $.child(div_3);

	$.snippet(node_1, () => $$props.end ?? $.noop);
	$.reset(div_3);
	$.reset(div);
	$.bind_this(div, ($$value) => $.set(wrapper, $$value), () => $.get(wrapper));

	$.template_effect(() => {
		styles = $.set_style(div_1, '', styles, { 'flex-basis': `${$.get(percent)}%` });
		$.set_attribute(div_2, 'aria-orientation', direction() === "horizontal" ? "vertical" : "horizontal");
		$.set_attribute(div_2, 'aria-valuenow', $.get(percent));
		styles_1 = $.set_style(div_3, '', styles_1, { 'flex-basis': `${100 - $.get(percent)}%` });
	});

	$.delegated('pointerdown', div_2, (event) => {
		event.preventDefault();
		$.set(dragging, true);
	});

	$.delegated('keydown', div_2, onKeydown);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['pointerdown', 'keydown']);
