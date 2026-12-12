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
	'page',
	'pageSize',
	'total',
	'siblingCount',
	'showSizeChanger',
	'pageSizes',
	'size',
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

var root = $.from_html(`<span class="wx-pagination-ellipsis svelte-z3fgc8" aria-hidden="true">…</span>`);
var root_1 = $.from_html(`<button type="button"> </button>`);
var root_2 = $.from_html(`<option> </option>`);
var root_3 = $.from_html(`<select class="wx-pagination-size svelte-z3fgc8" aria-label="每页条数"></select>`);
var root_4 = $.from_html(`<nav><button type="button" class="wx-pagination-button svelte-z3fgc8" data-page-action="first" aria-label="第一页">«</button> <button type="button" class="wx-pagination-button svelte-z3fgc8" data-page-action="prev" aria-label="上一页">‹</button> <!> <button type="button" class="wx-pagination-button svelte-z3fgc8" data-page-action="next" aria-label="下一页">›</button> <button type="button" class="wx-pagination-button svelte-z3fgc8" data-page-action="last" aria-label="最后一页">»</button> <span class="wx-pagination-jump svelte-z3fgc8"><span>跳至</span> <input class="wx-pagination-input svelte-z3fgc8" type="number" min="1" aria-label="跳转页码"/></span> <!></nav>`);

export default function Pagination($$anchor, $$props) {
	$.push($$props, true);

	const PAGE_ELLIPSIS = "ellipsis";
	const DEFAULT_PAGE_SIZES = [10, 20, 50];

	let page = $.prop($$props, 'page', 15, 1),
		pageSize = $.prop($$props, 'pageSize', 15, 10),
		total = $.prop($$props, 'total', 3, 0),
		siblingCount = $.prop($$props, 'siblingCount', 3, 1),
		showSizeChanger = $.prop($$props, 'showSizeChanger', 3, false),
		pageSizes = $.prop($$props, 'pageSizes', 3, DEFAULT_PAGE_SIZES),
		size = $.prop($$props, 'size', 3, "md"),
		rest = $.rest_props($$props, rest_excludes);

	/** 当前页，1-based；可绑定。 */
	/** 每页条数；可绑定。 */
	/** 当前页两侧页码数量。 */
	/** 可选每页条数。 */
	const totalPages = $.derived(() => total() <= 0 || pageSize() <= 0 ? 1 : Math.max(1, Math.ceil(total() / pageSize())));

	function clampPage(value) {
		return Math.min(Math.max(1, Math.trunc(value)), $.get(totalPages));
	}

	const current = $.derived(() => clampPage(page()));

	const sizes = $.derived(() => {
		if (!Array.isArray(pageSizes())) return DEFAULT_PAGE_SIZES;

		const values = pageSizes().filter((entry) => typeof entry === "number" && Number.isFinite(entry) && entry > 0);

		return values.length > 0 ? values : DEFAULT_PAGE_SIZES;
	});

	const items = $.derived(() => {
		const count = $.get(totalPages);

		if (count <= 7) return Array.from({ length: count }, (_, index) => index + 1);

		const sibling = Math.max(0, Math.trunc(siblingCount()));
		const start = Math.max(2, $.get(current) - sibling);
		const end = Math.min(count - 1, $.get(current) + sibling);
		const result = [1];

		if (start > 2) result.push(PAGE_ELLIPSIS);

		for (let index = start; index <= end; index += 1) result.push(index);

		if (end < count - 1) result.push(PAGE_ELLIPSIS);

		result.push(count);

		return result;
	});

	function go(nextPage) {
		const target = clampPage(nextPage);

		if (target === $.get(current)) return;

		page(target);
		$$props.actions?.change?.({ page: target, pageSize: pageSize() });
	}

	// 外部传入越界 page 时写回收敛值，保证 dataModel 与显示一致。
	$.user_effect(() => {
		if (page() !== $.get(current)) page($.get(current));
	});

	function changePageSize(nextSize) {
		if (!Number.isFinite(nextSize) || nextSize <= 0 || nextSize === pageSize()) return;

		pageSize(nextSize);
		page(1);
		$$props.actions?.change?.({ page: 1, pageSize: nextSize });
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

	var nav = root_4();

	$.attribute_effect(
		nav,
		($0) => ({
			...rest,
			class: 'wx-pagination',
			'aria-label': '分页',
			'data-size': size(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-z3fgc8'
	);

	var button = $.child(nav);
	var button_1 = $.sibling(button, 2);
	var node = $.sibling(button_1, 2);

	$.each(node, 19, () => $.get(items), (item, index) => item === "ellipsis" ? `gap-${index}` : item, ($$anchor, item) => {
		var fragment = $.comment();
		var node_1 = $.first_child(fragment);

		{
			var consequent = ($$anchor) => {
				var span = root();

				$.append($$anchor, span);
			};

			var alternate = ($$anchor) => {
				var button_2 = root_1();
				let classes;
				var text = $.only_child(button_2, true);

				$.template_effect(() => {
					classes = $.set_class(button_2, 1, 'wx-pagination-page svelte-z3fgc8', null, classes, { 'is-active': $.get(item) === $.get(current) });
					$.set_attribute(button_2, 'aria-label', `第 ${$.get(item)} 页`);
					$.set_attribute(button_2, 'aria-current', $.get(item) === $.get(current) ? "page" : undefined);
					$.set_text(text, $.get(item));
				});

				$.delegated('click', button_2, () => go($.get(item)));
				$.append($$anchor, button_2);
			};

			$.if(node_1, ($$render) => {
				if ($.get(item) === PAGE_ELLIPSIS) $$render(consequent); else $$render(alternate, -1);
			});
		}

		$.append($$anchor, fragment);
	});

	var button_3 = $.sibling(node, 2);
	var button_4 = $.sibling(button_3, 2);
	var span_1 = $.sibling(button_4, 2);
	var input_1 = $.sibling($.child(span_1), 2);

	$.remove_input_defaults(input_1);
	$.reset(span_1);

	var node_2 = $.sibling(span_1, 2);

	{
		var consequent_1 = ($$anchor) => {
			var select = root_3();

			$.each(select, 20, () => $.get(sizes), (size) => size, ($$anchor, size, $$index_1, $$array) => {
				var option = root_2();
				var text_1 = $.only_child(option);
				var option_value = {};

				$.template_effect(
					($0) => {
						$.set_text(text_1, `${size ?? ''} 条/页`);

						if (option_value !== (option_value = $0)) {
							option.value = (option.__value = option_value) ?? '';
						}
					},
					[() => String(size)]
				);

				$.append($$anchor, option);
			});

			$.reset(select);

			var select_value;

			$.init_select(select);

			$.template_effect(
				($0) => {
					if (select_value !== (select_value = $0)) {
						(
							select.value = (select.__value = select_value) ?? '',
							$.select_option(select, select_value)
						);
					}
				},
				[() => String(pageSize())]
			);

			$.delegated('change', select, (event) => changePageSize(Number(event.currentTarget.value)));
			$.append($$anchor, select);
		};

		$.if(node_2, ($$render) => {
			if (showSizeChanger()) $$render(consequent_1);
		});
	}

	$.reset(nav);

	$.template_effect(() => {
		button.disabled = $.get(current) <= 1;
		button_1.disabled = $.get(current) <= 1;
		button_3.disabled = $.get(current) >= $.get(totalPages);
		button_4.disabled = $.get(current) >= $.get(totalPages);
		$.set_attribute(input_1, 'max', $.get(totalPages));
		$.set_value(input_1, $.get(current));
	});

	$.delegated('click', button, () => go(1));
	$.delegated('click', button_1, () => go($.get(current) - 1));
	$.delegated('click', button_3, () => go($.get(current) + 1));
	$.delegated('click', button_4, () => go($.get(totalPages)));

	$.delegated('change', input_1, (event) => {
		const input = event.currentTarget;
		const value = Number(input.value);

		if (!Number.isFinite(value) || value < 1 || value > $.get(totalPages)) {
			input.value = String($.get(current));

			return;
		}

		go(value);
	});

	$.append($$anchor, nav);
	$.pop();
}

$.delegate(['click', 'change']);
