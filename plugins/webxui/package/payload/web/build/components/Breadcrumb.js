import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { safeHref } from "./href.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'maxItems',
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

var root = $.from_html(`<span class="wx-breadcrumb-sep svelte-xeihe5" aria-hidden="true">/</span>`);
var root_1 = $.from_html(`<span class="wx-breadcrumb-ellipsis svelte-xeihe5" aria-hidden="true" title="已折叠的中间层级">…</span>`);
var root_2 = $.from_html(`<span class="wx-breadcrumb-current svelte-xeihe5" aria-current="page"> </span>`);
var root_3 = $.from_html(`<a class="wx-breadcrumb-link svelte-xeihe5"> </a>`);
var root_4 = $.from_html(`<span class="wx-breadcrumb-text"> </span>`);
var root_5 = $.from_html(`<li class="wx-breadcrumb-item svelte-xeihe5"><!> <!></li>`);
var root_6 = $.from_html(`<nav><ol class="wx-breadcrumb-list svelte-xeihe5"></ol></nav>`);

export default function Breadcrumb($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		maxItems = $.prop($$props, 'maxItems', 3, 0),
		rest = $.rest_props($$props, rest_excludes);

	/** `{ label, href? }[]`。 */
	/** 0 不折叠；≥3 时保留首尾、中间用省略号。 */
	const crumbs = $.derived(() => {
		if (!Array.isArray(items())) return [];

		const parsed = items().flatMap((entry) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const label = typeof record.label === "string" ? record.label : "";

			if (label === "") return [];

			const rawHref = typeof record.href === "string" ? safeHref(record.href) : undefined;

			return [{ label, ...rawHref === undefined ? {} : { href: rawHref } }];
		});

		return parsed.map((crumb, index) => ({ ...crumb, current: index === parsed.length - 1 }));
	});

	const visible = $.derived(() => {
		const limit = Math.trunc(maxItems());

		if (limit < 3 || $.get(crumbs).length <= limit) return $.get(crumbs);

		return [
			...$.get(crumbs).slice(0, limit - 2),
			{ label: "…", current: false, ellipsis: true },
			...$.get(crumbs).slice(-1)
		];
	});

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

	var nav = root_6();

	$.attribute_effect(
		nav,
		($0) => ({
			...rest,
			class: 'wx-breadcrumb',
			'aria-label': '面包屑',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-xeihe5'
	);

	var ol = $.child(nav);

	$.each(ol, 21, () => $.get(visible), $.index, ($$anchor, crumb, index) => {
		var li = root_5();
		var node = $.child(li);

		{
			var consequent = ($$anchor) => {
				var span = root();

				$.append($$anchor, span);
			};

			$.if(node, ($$render) => {
				if (index > 0) $$render(consequent);
			});
		}

		var node_1 = $.sibling(node, 2);

		{
			var consequent_1 = ($$anchor) => {
				var span_1 = root_1();

				$.append($$anchor, span_1);
			};

			var consequent_2 = ($$anchor) => {
				var span_2 = root_2();
				var text = $.only_child(span_2, true);

				$.template_effect(() => $.set_text(text, $.get(crumb).label));
				$.append($$anchor, span_2);
			};

			var consequent_3 = ($$anchor) => {
				var a = root_3();
				var text_1 = $.only_child(a, true);

				$.template_effect(() => {
					$.set_attribute(a, 'href', $.get(crumb).href);
					$.set_text(text_1, $.get(crumb).label);
				});

				$.append($$anchor, a);
			};

			var alternate = ($$anchor) => {
				var span_3 = root_4();
				var text_2 = $.only_child(span_3, true);

				$.template_effect(() => $.set_text(text_2, $.get(crumb).label));
				$.append($$anchor, span_3);
			};

			$.if(node_1, ($$render) => {
				if ($.get(crumb).ellipsis) $$render(consequent_1); else if ($.get(crumb).current) $$render(consequent_2, 1); else if ($.get(crumb).href !== undefined) $$render(consequent_3, 2); else $$render(alternate, -1);
			});
		}

		$.reset(li);
		$.append($$anchor, li);
	});

	$.reset(ol);
	$.reset(nav);
	$.append($$anchor, nav);
	$.pop();
}
